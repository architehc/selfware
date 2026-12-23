import CoreLocation
import Foundation
import Network
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
import XCTest

final class SelfwareSubstrateSimulatorTests: XCTestCase {
    func testSimulatorRustFfiEndToEndVoiceMorphActionRollbackAndZeroEgress() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.simulator-tests.\(UUID().uuidString)",
            account: "sim-aes256-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.destroy() }

        // 1. Live Rust device probe inside the iOS Simulator
        let probe = try client.probeDevice()
        XCTAssertGreaterThan(probe.totalRamBytes, 0)
        XCTAssertGreaterThanOrEqual(probe.recommendedMaxContext, 2048)
        XCTAssertFalse(probe.jetsamTier.isEmpty)

        // 2. Voice-morph v1 private migraine tracker
        let v1Result = try client.voiceCommand(
            transcript: "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart",
            activeAppId: nil
        )
        XCTAssertTrue(v1Result.ok)
        let bundle = try XCTUnwrap(v1Result.bundle, "Expected v1 MicroAppBundle from voiceCommand")
        XCTAssertEqual(bundle.version, 1)
        XCTAssertFalse(bundle.appId.isEmpty)
        XCTAssertGreaterThan(bundle.ui.totalNodeCount(), 0)

        // 3. Dispatch real interactive action logging severity 7 migraine with trigger "bright screens"
        let actionResult = try client.dispatchAction(
            appId: bundle.appId,
            actionId: "append_entry",
            inputs: [
                "date": "2026-12-03",
                "severity": 7,
                "trigger": "bright screens",
                "symptom": "throbbing visual aura",
                "medication": "sumatriptan 50mg",
                "dose_taken": true,
            ]
        )
        XCTAssertTrue(actionResult.ok)
        XCTAssertEqual(actionResult.appId, bundle.appId)
        XCTAssertEqual(actionResult.renderedState.recordCounts["daily_logs"], 1)
        let loggedRows = try XCTUnwrap(actionResult.renderedState.collections["daily_logs"])
        XCTAssertEqual(loggedRows.count, 1)
        XCTAssertEqual(loggedRows.first?["severity"]?.doubleValue, 7.0)
        XCTAssertEqual(loggedRows.first?["trigger"]?.stringValue, "bright screens")

        // 4. Verify encrypted `data.enc` ciphertext exists on disk with ZERO plaintext "bright screens" leakage
        let dataEncURL = vaultDir
            .appendingPathComponent("apps", isDirectory: true)
            .appendingPathComponent(bundle.appId, isDirectory: true)
            .appendingPathComponent("data.enc", isDirectory: false)
        XCTAssertTrue(fm.fileExists(atPath: dataEncURL.path), "Expected encrypted data.enc at \(dataEncURL.path)")
        let ciphertextBytes = try Data(contentsOf: dataEncURL)
        XCTAssertGreaterThan(ciphertextBytes.count, 32)
        let leakedNeedle = Data("bright screens".utf8)
        XCTAssertNil(
            ciphertextBytes.range(of: leakedNeedle),
            "Plaintext trigger 'bright screens' must NEVER appear in encrypted data.enc"
        )
        let leakedMedication = Data("sumatriptan".utf8)
        XCTAssertNil(
            ciphertextBytes.range(of: leakedMedication),
            "Plaintext medication 'sumatriptan' must NEVER appear in encrypted data.enc"
        )

        // 5. Voice-morph v2 upgrade: add medication checklist + dark violet theme
        let v2Result = try client.voiceCommand(
            transcript: "Add a medication checklist and switch the theme to dark violet",
            activeAppId: bundle.appId
        )
        XCTAssertTrue(v2Result.ok)
        let v2Bundle = try XCTUnwrap(v2Result.bundle, "Expected upgraded v2 MicroAppBundle")
        XCTAssertEqual(v2Bundle.appId, bundle.appId)
        XCTAssertEqual(v2Bundle.version, 2)
        XCTAssertTrue(v2Bundle.canRollback)

        // 6. Rollback atomically to v1 and verify encrypted user records survived intact
        let rolledBack = try client.rollbackMicroApp(appId: bundle.appId)
        XCTAssertEqual(rolledBack.appId, bundle.appId)
        XCTAssertEqual(rolledBack.version, 1)

        let reloaded = try client.getMicroApp(appId: bundle.appId)
        XCTAssertEqual(reloaded.version, 1)
        let survivedRows = try XCTUnwrap(reloaded.renderedState?.collections["daily_logs"])
        XCTAssertEqual(survivedRows.count, 1, "Encrypted user records must survive rollback to v1")
        XCTAssertEqual(survivedRows.first?["trigger"]?.stringValue, "bright screens")
        XCTAssertEqual(survivedRows.first?["severity"]?.doubleValue, 7.0)

        // 7. Live JEPA next-step prediction via Rust FFI (0 decode tokens, < 128 KiB footprint)
        let jepaReport = try client.jepaSuggestNextSteps(
            transcript: "Track weekly migraine trend",
            activeAppId: bundle.appId,
            topK: 3
        )
        XCTAssertFalse(jepaReport.suggestions.isEmpty)
        XCTAssertEqual(jepaReport.generatedTokens, 0)
        XCTAssertGreaterThan(jepaReport.modelFootprintBytes, 0)
        XCTAssertLessThan(jepaReport.modelFootprintBytes, 131_072)

        // 8. Assert zero cloud egress and Air-Gap Hard Lock via live Rust Privacy Ledger
        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertEqual(ledger.lanBytesSent, 0)
        XCTAssertTrue(ledger.airGapLocked)
        XCTAssertEqual(ledger.privacyMode, .sovereignDeviceOnly)
    }

    @MainActor
    func testSimulatorDeviceConditionMonitorPassiveAndSimulated() {
        let passive = DeviceConditionMonitor(arguments: ["SelfwareSubstrate"], enableHardwareMonitors: true)
        XCTAssertFalse(passive.overrides.uiTestSeed)
        XCTAssertFalse(passive.snapshot.camera.authorizationLabel.isEmpty)
        XCTAssertFalse(passive.snapshot.location.authorizationLabel.isEmpty)

        let simulated = DeviceConditionMonitor(
            arguments: [
                "SelfwareSubstrate",
                "-SELFWARE_SIMULATE_THERMAL", "fair",
                "-SELFWARE_SIMULATE_NETWORK", "4g",
                "-SELFWARE_SIMULATE_BIOMETRIC", "matched",
                "-SELFWARE_SIMULATE_LOCATION", "37.7749,-122.4194",
                "-SELFWARE_SIMULATE_BATTERY", "82",
            ],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(simulated.snapshot.batteryThermal.thermalLevel, .fair)
        XCTAssertEqual(simulated.snapshot.batteryThermal.batteryPercent, 82)
        XCTAssertEqual(simulated.snapshot.network.radioProfile, "4G")
        XCTAssertEqual(simulated.snapshot.biometrics.lastOutcome, "Simulated Matched")
        XCTAssertEqual(simulated.snapshot.location.formattedCoordinates, "37.7749, -122.4194")

        // M2.2 Iteration 2 hardening: invalid GPS, BrowserStack network tokens, reset, unknown, failed biometric, and Kanban columns.
        let invalidGps = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_LOCATION", "999,-999"],
            enableHardwareMonitors: false
        )
        XCTAssertNil(invalidGps.overrides.locationCoords)
        XCTAssertEqual(invalidGps.snapshot.location.formattedCoordinates, "Not sampled")

        let lossy2g = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "2g-gprs-lossy"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(lossy2g.snapshot.network.radioProfile, "2G")
        XCTAssertTrue(lossy2g.snapshot.network.isConstrained)

        let resetNet = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "reset"],
            enableHardwareMonitors: false
        )
        XCTAssertNil(resetNet.overrides.networkProfile)
        XCTAssertEqual(resetNet.snapshot.network.availability, .unavailable)

        let unknownNet = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_NETWORK", "unknown-net"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(unknownNet.snapshot.network.statusLabel, "Unknown/Unsupported (unknown-net)")
        XCTAssertFalse(unknownNet.snapshot.network.isConstrained)
        XCTAssertEqual(unknownNet.snapshot.network.availability, .unavailable)

        let failedBio = DeviceConditionMonitor(
            arguments: ["SelfwareSubstrate", "-SELFWARE_SIMULATE_BIOMETRIC", "failed"],
            enableHardwareMonitors: false
        )
        XCTAssertEqual(failedBio.snapshot.biometrics.lastOutcome, "Simulated Failed")

        XCTAssertEqual(
            SubstrateRendererView.normalizeKanbanColumns([" ", ""]),
            ["To Do", "In Progress", "Done"]
        )
        XCTAssertEqual(
            SubstrateRendererView.normalizeKanbanColumns((1...10).map { "Col \($0)" }).count,
            8
        )

        // M2.2b fail-closed DeviceConditionMonitor & Air-Gap counter honesty assertions.
        XCTAssertNil(passive.snapshot.uidTxBytes)
        XCTAssertEqual(DeviceConditionMonitor.classifyNetworkPathStatus(.unsatisfied).availability, .unavailable)
        XCTAssertEqual(DeviceConditionMonitor.classifyNetworkPathStatus(.requiresConnection).availability, .unavailable)
        XCTAssertEqual(DeviceConditionMonitor.resolveLocationStatus(.authorizedAlways, hasSample: false).availability, .unavailable)
        #if os(iOS)
        XCTAssertEqual(DeviceConditionMonitor.resolveLocationStatus(.authorizedWhenInUse, hasSample: false).availability, .unavailable)
        #endif
        XCTAssertEqual(
            DeviceConditionMonitor.resolveBatteryThermalAvailability(
                batteryPercent: nil,
                hasThermalOverride: false,
                hasBatteryOverride: false
            ),
            .unavailable
        )
        if passive.snapshot.batteryThermal.batteryPercent == nil {
            XCTAssertEqual(passive.snapshot.batteryThermal.availability, .unavailable)
        }

        let unmeasuredAirGap = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: passive.snapshot.uidTxBytes,
            hasLiveLedger: true
        )
        XCTAssertNotEqual(unmeasuredAirGap.heroLevel, .verified)
        XCTAssertNotEqual(unmeasuredAirGap.ledgerLevel, .verified)
        XCTAssertEqual(unmeasuredAirGap.ledgerLabel, "HARD-LOCKED (UNMEASURED)")

        let measuredAirGap = SubstrateAppCoordinator.resolveAirGapStatus(
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            uidTxBytes: 0,
            hasLiveLedger: true
        )
        XCTAssertEqual(measuredAirGap.heroLevel, .verified)
        XCTAssertEqual(measuredAirGap.ledgerLevel, .verified)
    }

    func testSimulatorPhiMascotGeometryMoodsAndVisemes() {
        // Parametric head Gaussian-ear symmetry
        for step in 0...36 {
            let t = (Double(step) / 36.0) * (Double.pi * 2.0)
            let p = PhiParametricGeometry.headPoint(t: t, ears: PhiParametricGeometry.earsRest)
            let mirrored = PhiParametricGeometry.headPoint(t: Double.pi - t, ears: PhiParametricGeometry.earsRest)
            XCTAssertEqual(p.x, -mirrored.x, accuracy: 1e-9)
            XCTAssertEqual(p.y, mirrored.y, accuracy: 1e-9)
        }

        // Golden-spiral tail quarter-turn decay ratio == PHI
        let curl = PhiParametricGeometry.curlRest
        let quarterTurnU = Double.pi / (2.0 * 5.2 * curl)
        let s0 = PhiParametricGeometry.tailSample(u: 0.15, curl: curl)
        let s1 = PhiParametricGeometry.tailSample(u: 0.15 + quarterTurnU, curl: curl)
        XCTAssertEqual(s0.radius / s1.radius, PhiParametricGeometry.PHI, accuracy: 1e-6)

        // All 12 moods & 10 Preston Blair visemes
        XCTAssertEqual(PhiMood.allCases.count, 12)
        for mood in PhiMood.allCases {
            XCTAssertFalse(mood.spec.statusText.isEmpty)
            XCTAssertEqual(HexColor.parse(mood.spec.accentHex).hex, mood.spec.accentHex.uppercased())
        }

        XCTAssertEqual(PhiViseme.allCases.count, 10)
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "phi"), [.fv, .ai])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "selfware"), [.etc, .e, .lTh, .fv, .wq, .e, .etc])
        XCTAssertEqual(PhiVisemeMapper.dominantViseme(forWord: "   "), .rest)
    }

    func testSimulatorAll27WidgetsDecodeCleanly() throws {
        let json = """
        {
          "app_id": "sim-all-27-widgets",
          "name": "All 27 Widgets Verification",
          "version": 1,
          "accent_hex": "#7C3AED",
          "ui": {
            "id": "root",
            "type": "VStack",
            "spacing": 10,
            "children": [
              { "id": "sb", "type": "SearchBar", "placeholder": "Filter...", "target_collection": "items" },
              {
                "id": "tg",
                "type": "TabGroup",
                "active_tab_id": "t1",
                "tabs": [
                  {
                    "id": "t1",
                    "title": "Main",
                    "content": {
                      "id": "c1",
                      "type": "Card",
                      "title": "Summary",
                      "children": [
                        { "id": "tx", "type": "Text", "text": "Hello Phi" },
                        { "id": "md", "type": "Markdown", "text": "**On-device**" },
                        {
                          "id": "hs",
                          "type": "HStack",
                          "children": [
                            { "id": "mt", "type": "Metric", "title": "Score", "value": "10", "unit": "pts" },
                            { "id": "pb", "type": "ProgressBar", "label": "Goal", "value_key": "goal", "goal": 100 }
                          ]
                        },
                        { "id": "lc", "type": "LineChart", "title": "Trend", "points": [{ "label": "D1", "value": 4 }] },
                        { "id": "bc", "type": "BarChart", "title": "Bars", "collection": "items", "x_field": "d", "y_field": "v" }
                      ]
                    }
                  }
                ]
              },
              {
                "id": "fm",
                "type": "Form",
                "title": "Entry",
                "action_id": "save",
                "children": [
                  { "id": "sl", "type": "Slider", "label": "Pain", "field": "pain", "min": 1, "max": 10, "step": 1 },
                  { "id": "ni", "type": "NumberInput", "label": "Dose", "field": "dose", "min": 0, "max": 1000 },
                  { "id": "sc", "type": "SegmentedControl", "label": "Level", "field": "lvl", "options": ["Low", "High"] },
                  { "id": "dp", "type": "DatePicker", "label": "When", "field": "when", "include_time": true },
                  { "id": "ti", "type": "TextInput", "title": "Notes", "state_key": "notes" },
                  { "id": "to", "type": "Toggle", "title": "Active", "state_key": "active" },
                  { "id": "bt", "type": "Button", "title": "Save", "action_id": "save" }
                ]
              },
              { "id": "cl", "type": "Checklist", "title": "Steps", "collection": "steps" },
              { "id": "ls", "type": "List", "title": "Entries", "items": [{ "id": "i1", "title": "Row 1" }] },
              { "id": "tb", "type": "Table", "title": "Matrix", "columns": ["A", "B"], "rows": [["1", "2"]] },
              { "id": "tm", "type": "Timer", "title": "Focus", "duration_seconds": 60 },
              { "id": "vp", "type": "VoicePromptButton", "title": "Ask Phi", "prompt": "Add chart" },
              { "id": "sg", "type": "SuggestionChips", "title": "Next", "source_key": "proactive_chips", "max_chips": 2, "action_id": "save" },
              { "id": "kb", "type": "KanbanBoard", "title": "Board", "collection": "tasks", "title_field": "title", "status_field": "status", "columns": ["To Do", "Done"], "move_action_id": "move", "add_action_id": "add" },
              { "id": "fd", "type": "FlashcardDeck", "title": "Deck", "collection": "cards", "front_field": "front", "back_field": "back", "review_action_id": "review" }
            ]
          }
        }
        """

        let bundle = try JSONDecoder().decode(
            MicroAppBundle.self,
            from: XCTUnwrap(json.data(using: .utf8))
        )
        let decodedKinds = bundle.ui.distinctKinds()
        XCTAssertEqual(decodedKinds.count, 27)
        XCTAssertEqual(decodedKinds, Set(UiNodeKind.allCases).subtracting([.grid]))
    }

    func testSimulatorAll25WidgetsWithGridAndTemplatesDecodeCleanly() throws {
        let json = """
        {
          "app_id": "sim-all-28-widgets",
          "name": "All 28 Widgets + Grid Verification",
          "version": 1,
          "layout_template": "dashboard_grid",
          "ui": {
            "id": "root-grid",
            "type": "Grid",
            "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
            "min_item_width": 150.0,
            "spacing": 12.0,
            "spans": [{ "compact": 1, "flagship": 2, "foldable": 2, "tablet": 2 }, 1],
            "children": [
              { "id": "sb", "type": "SearchBar", "placeholder": "Filter...", "target_collection": "items" },
              {
                "id": "tg",
                "type": "TabGroup",
                "active_tab_id": "t1",
                "tabs": [
                  {
                    "id": "t1",
                    "title": "Main",
                    "content": {
                      "id": "c1",
                      "type": "Card",
                      "title": "Summary",
                      "children": [
                        { "id": "tx", "type": "Text", "text": "Hello Phi" },
                        { "id": "md", "type": "Markdown", "text": "**On-device**" },
                        {
                          "id": "hs",
                          "type": "HStack",
                          "wrap_on_compact": true,
                          "children": [
                            { "id": "mt", "type": "Metric", "title": "Score", "value": "10", "unit": "pts" },
                            { "id": "pb", "type": "ProgressBar", "label": "Goal", "value_key": "goal", "goal": 100 }
                          ]
                        },
                        { "id": "lc", "type": "LineChart", "title": "Trend", "points": [{ "label": "D1", "value": 4 }] },
                        { "id": "bc", "type": "BarChart", "title": "Bars", "collection": "items", "x_field": "d", "y_field": "v" }
                      ]
                    }
                  }
                ]
              },
              {
                "id": "fm",
                "type": "Form",
                "title": "Entry",
                "action_id": "save",
                "children": [
                  { "id": "sl", "type": "Slider", "label": "Pain", "field": "pain", "min": 1, "max": 10, "step": 1 },
                  { "id": "ni", "type": "NumberInput", "label": "Dose", "field": "dose", "min": 0, "max": 1000 },
                  { "id": "sc", "type": "SegmentedControl", "label": "Level", "field": "lvl", "options": ["Low", "High"] },
                  { "id": "dp", "type": "DatePicker", "label": "When", "field": "when", "include_time": true },
                  { "id": "ti", "type": "TextInput", "title": "Notes", "state_key": "notes" },
                  { "id": "to", "type": "Toggle", "title": "Active", "state_key": "active" },
                  { "id": "bt", "type": "Button", "title": "Save", "action_id": "save" }
                ]
              },
              { "id": "cl", "type": "Checklist", "title": "Steps", "collection": "steps" },
              { "id": "ls", "type": "List", "title": "Entries", "items": [{ "id": "i1", "title": "Row 1" }] },
              { "id": "tb", "type": "Table", "title": "Data", "columns": ["A", "B"], "rows": [["1", "2"]] },
              { "id": "tm", "type": "Timer", "title": "Focus", "duration_seconds": 60 },
              { "id": "vp", "type": "VoicePromptButton", "title": "Ask Phi", "prompt": "Add chart" },
              { "id": "sg", "type": "SuggestionChips", "title": "Next", "source_key": "proactive_chips", "max_chips": 2, "action_id": "save" },
              { "id": "kb", "type": "KanbanBoard", "title": "Board", "collection": "tasks", "title_field": "title", "status_field": "status", "columns": ["To Do", "Done"], "move_action_id": "move", "add_action_id": "add" },
              { "id": "fd", "type": "FlashcardDeck", "title": "Deck", "collection": "cards", "front_field": "front", "back_field": "back", "review_action_id": "review" },
              { "id": "vs", "type": "VStack", "children": [{ "id": "tx2", "type": "Text", "text": "Grid leaf" }] }
            ]
          }
        }
        """

        let bundle = try JSONDecoder().decode(
            MicroAppBundle.self,
            from: XCTUnwrap(json.data(using: .utf8))
        )
        let decodedKinds = bundle.ui.distinctKinds()
        XCTAssertEqual(decodedKinds.count, 28)
        XCTAssertEqual(decodedKinds, Set(UiNodeKind.allCases))
        XCTAssertEqual(bundle.layoutTemplate, .dashboardGrid)
        XCTAssertEqual(bundle.ui.gridColumns, ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4))
    }

    func testSimulatorUniversalPhonePeripheralsZeroTrustAndBench() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-peripherals-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.sim-peripherals.\(UUID().uuidString)",
            account: "sim-peripherals-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.destroy() }

        func parseObj(_ json: String) throws -> [String: Any] {
            let data = try XCTUnwrap(json.data(using: .utf8))
            return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        }

        // 1. 12-interface live iOS Simulator inventory -> Rust FFI
        let inventoryJson = ApplePeripheralBridge.probeInventoryJson()
        let inventoryObj = try parseObj(inventoryJson)
        XCTAssertEqual(inventoryObj["platform"] as? String, "ios")
        XCTAssertEqual(inventoryObj["airgap_verified"] as? Bool, false)
        let syncObj = try parseObj(try client.updatePeripheralInventory(json: inventoryJson))
        XCTAssertEqual(syncObj["ok"] as? Bool, true)
        XCTAssertEqual(syncObj["interfaces_reported"] as? Int, 12)
        XCTAssertEqual(syncObj["airgap_verified"] as? Bool, false)

        // 2. Deny-by-default -> unconfirmed reject -> confirmed allow -> background block -> kill-switch
        let baseMs: UInt64 = 1_765_000_000_000
        let bleScanCmd = #"{"cmd":"ble_scan","service_uuids":["180D"],"timeout_ms":1500}"#
        let telemetryCmd = #"{"cmd":"read_system_telemetry"}"#
        let hapticCmd = #"{"cmd":"trigger_haptic","pattern":"success_pulse","intensity":0.85,"duration_ms":50}"#

        let denyDefault = try parseObj(
            try client.authorizePeripheralCommand(
                appId: "sim_vitals",
                commandJson: bleScanCmd,
                nowMs: baseMs,
                isForeground: true,
                usbVid: -1
            )
        )
        XCTAssertEqual(denyDefault["allowed"] as? Bool, false)
        XCTAssertEqual(denyDefault["reason"] as? String, "no_active_grant")

        let unconfirmedGrant = """
        {"app_id":"sim_vitals","interface":"ble_gatt","scope":{"kind":"foreground_session"},"granted_at_ms":\(baseMs),"allowed_ble_services":["180D"],"user_confirmed":false}
        """
        let rejectObj = try parseObj(try client.authorizePeripheralGrant(json: unconfirmedGrant))
        XCTAssertEqual(rejectObj["ok"] as? Bool, false)

        let confirmedBleGrant = """
        {"app_id":"sim_vitals","interface":"ble_gatt","scope":{"kind":"foreground_session"},"granted_at_ms":\(baseMs),"allowed_ble_services":["180D"],"user_confirmed":true}
        """
        let confirmedTelGrant = """
        {"app_id":"sim_vitals","interface":"system_telemetry","scope":{"kind":"foreground_session"},"granted_at_ms":\(baseMs),"user_confirmed":true}
        """
        let confirmedHapticGrant = """
        {"app_id":"sim_vitals","interface":"haptics","scope":{"kind":"foreground_session"},"granted_at_ms":\(baseMs),"user_confirmed":true}
        """
        XCTAssertEqual((try parseObj(try client.authorizePeripheralGrant(json: confirmedBleGrant)))["ok"] as? Bool, true)
        XCTAssertEqual((try parseObj(try client.authorizePeripheralGrant(json: confirmedTelGrant)))["ok"] as? Bool, true)
        XCTAssertEqual((try parseObj(try client.authorizePeripheralGrant(json: confirmedHapticGrant)))["ok"] as? Bool, true)

        let allowFg = try parseObj(
            try client.authorizePeripheralCommand(
                appId: "sim_vitals",
                commandJson: bleScanCmd,
                nowMs: baseMs + 100,
                isForeground: true,
                usbVid: -1
            )
        )
        XCTAssertEqual(allowFg["allowed"] as? Bool, true)

        let blockBg = try parseObj(
            try client.authorizePeripheralCommand(
                appId: "sim_vitals",
                commandJson: bleScanCmd,
                nowMs: baseMs + 200,
                isForeground: false,
                usbVid: -1
            )
        )
        XCTAssertEqual(blockBg["allowed"] as? Bool, false)
        XCTAssertEqual(blockBg["reason"] as? String, "background_covert_blocked")

        // Authorized live iOS Simulator execution (SystemTelemetry + safe Haptics no-op)
        let telRes = try parseObj(
            ApplePeripheralBridge.executeAuthorizedCommand(
                client: client,
                appId: "sim_vitals",
                commandJson: telemetryCmd,
                nowMs: baseMs + 300,
                isForeground: true
            )
        )
        XCTAssertEqual(telRes["ok"] as? Bool, true)
        XCTAssertEqual(telRes["airgap_verified"] as? Bool, false)
        let telPayload = try XCTUnwrap(telRes["payload"] as? [String: Any])
        XCTAssertEqual(telPayload["platform"] as? String, "ios")
        XCTAssertGreaterThan((telPayload["total_ram_mb"] as? NSNumber)?.uint64Value ?? 0, 0)

        let hapticRes = try parseObj(
            ApplePeripheralBridge.executeAuthorizedCommand(
                client: client,
                appId: "sim_vitals",
                commandJson: hapticCmd,
                nowMs: baseMs + 350,
                isForeground: true
            )
        )
        XCTAssertEqual(hapticRes["ok"] as? Bool, true)
        XCTAssertEqual(hapticRes["interface"] as? String, "haptics")

        // Panic kill-switch
        let panicObj = try parseObj(try client.revokePeripherals(appId: nil))
        XCTAssertEqual(panicObj["ok"] as? Bool, true)
        XCTAssertEqual(panicObj["panic_kill_switch"] as? Bool, true)
        XCTAssertEqual(panicObj["remaining_grants"] as? Int, 0)

        // 3. BLE 0x2A37, NFC NDEF 1.0 ("Aspirin 81mg"), and Prompt Recommender
        let hrObj = try parseObj(try client.decodeBleCharacteristic(uuid: "0x2A37", payloadHex: "0648"))
        XCTAssertEqual((hrObj["decoded"] as? [String: Any])?["bpm"] as? Int, 72)

        let ndefObj = try parseObj(try client.decodeNdef(payloadHex: "d1010f5402656e4173706972696e2038316d67"))
        let ndefRecords = try XCTUnwrap(ndefObj["records"] as? [[String: Any]])
        XCTAssertEqual((ndefRecords.first?["decoded_text"] as? [String: Any])?["text"] as? String, "Aspirin 81mg")

        let recObj = try parseObj(try client.recommendPeripherals(prompt: "Track heart rate chest strap and NFC pill bottle"))
        let recs = try XCTUnwrap(recObj["recommendations"] as? [[String: Any]])
        let recSet = Set(recs.compactMap { $0["interface"] as? String })
        XCTAssertTrue(recSet.contains("ble_gatt"))
        XCTAssertTrue(recSet.contains("nfc_ndef"))

        // 4. Live iOS Simulator Rust + Swift FFI benchmark
        let rustBench = try parseObj(try client.benchmarkPeripherals(iterations: 1000))
        XCTAssertEqual(rustBench["ok"] as? Bool, true)
        let rustReport = try XCTUnwrap(rustBench["report"] as? [String: Any])
        XCTAssertEqual(rustReport["airgap_verified"] as? Bool, false)
        XCTAssertEqual((rustReport["metrics"] as? [[String: Any]])?.count, 10)

        let auditObj = try parseObj(try client.peripheralAuditJson())
        XCTAssertEqual(auditObj["ok"] as? Bool, true)
        XCTAssertEqual(auditObj["airgap_verified"] as? Bool, false)

        // Verify PrivacyInfo.xcprivacy is bundled in the app container
        let privacyManifestURL = Bundle.main.url(forResource: "PrivacyInfo", withExtension: "xcprivacy")
        XCTAssertNotNil(privacyManifestURL, "Expected PrivacyInfo.xcprivacy bundled inside SelfwareSubstrate.app")

        // Print simulator benchmark JSON line
        if let reportData = try? JSONSerialization.data(withJSONObject: rustReport, options: [.sortedKeys]),
           let reportStr = String(data: reportData, encoding: .utf8)
        {
            print("IOS_SIM_PERIPHERALS_BENCH_JSON=\(reportStr)")
        }
    }

    #if canImport(UIKit)
    @MainActor
    func testSimulatorZeroChromeFullscreenOrbRadialRingAndMultiViewportGridGeometry() throws {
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

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.sim-ui.\(UUID().uuidString)",
            account: "sim-ui-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.destroy() }

        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )

        let gridBundle = MicroAppBundle(
            appId: "sim-responsive-grid",
            name: "Responsive Grid Studio",
            version: 1,
            summary: "Multi-viewport Grid & HStack verification",
            ui: UiNode(
                id: "root_grid",
                kind: .grid,
                spacing: 12,
                children: [
                    UiNode(
                        id: "hero_card",
                        kind: .card,
                        title: "Overview",
                        children: [
                            UiNode(
                                id: "metrics_hs",
                                kind: .hStack,
                                spacing: 8,
                                children: [
                                    UiNode(id: "m1", kind: .metric, title: "HR", value: "68", unit: "bpm"),
                                    UiNode(id: "m2", kind: .metric, title: "SpO2", value: "99", unit: "%"),
                                    UiNode(id: "m3", kind: .metric, title: "Temp", value: "36.8", unit: "°C"),
                                ],
                                wrapOnCompact: true
                            )
                        ]
                    ),
                    UiNode(id: "trend", kind: .lineChart, title: "Trend", points: [
                        UiChartPoint(label: "T-2", value: 4),
                        UiChartPoint(label: "T-1", value: 6),
                    ]),
                    UiNode(id: "actions", kind: .button, title: "Sync Locally", action: "sync"),
                    UiNode(id: "notes", kind: .text, text: "0 B cloud verified."),
                ],
                gridColumns: ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4),
                minItemWidth: 150,
                spans: [ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2)]
            ),
            layoutTemplate: .dashboardGrid
        )

        let viewports: [(name: String, width: CGFloat, height: CGFloat, top: CGFloat, bottom: CGFloat, expectedCols: Int)] = [
            ("compact_375", 375, 812, 59, 34, 1),
            ("flagship_402", 402, 874, 62, 34, 2),
            ("foldable_680", 680, 820, 24, 20, 3),
            ("tablet_1024", 1024, 1366, 24, 20, 4),
        ]

        func collectViews<T: UIView>(ofType type: T.Type, in root: UIView) -> [T] {
            var found: [T] = []
            if let match = root as? T {
                found.append(match)
            }
            for sub in root.subviews {
                found.append(contentsOf: collectViews(ofType: type, in: sub))
            }
            return found
        }

        for vp in viewports {
            let vpMetrics = ViewportMetrics(
                width: Double(vp.width),
                height: Double(vp.height),
                safeArea: SafeAreaInsets(top: Double(vp.top), bottom: Double(vp.bottom), leading: 0, trailing: 0)
            )
            let orbController = FloatingPhiOrbController(
                viewport: vpMetrics,
                enableAutomaticIdleTimers: false
            )

            // 1. Host fullscreen SelfwareSubstrateRootView and verify zero UITabBar / UINavigationBar chrome
            let rootView = SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController)
            let host = UIHostingController(rootView: rootView)
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: vp.width, height: vp.height))
            window.rootViewController = host
            window.makeKeyAndVisible()
            host.additionalSafeAreaInsets = UIEdgeInsets(top: vp.top, left: 0, bottom: vp.bottom, right: 0)
            host.view.frame = window.bounds
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.06))

            XCTAssertEqual(host.view.bounds.width, vp.width, accuracy: 1.0, "Canvas width mismatch on \(vp.name)")
            XCTAssertEqual(host.view.bounds.height, vp.height, accuracy: 1.0, "Canvas height mismatch on \(vp.name)")
            XCTAssertTrue(collectViews(ofType: UITabBar.self, in: host.view).isEmpty, "Unexpected UITabBar chrome on \(vp.name)")
            XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: host.view).isEmpty, "Unexpected UINavigationBar chrome on \(vp.name)")

            // Verify Floating Phi Orb & 6-Action Radial Ring stay strictly inside safe-area bounds
            let orbR = orbController.orbDiameter * 0.5
            XCTAssertGreaterThanOrEqual(orbController.position.x - orbR, 0, "Orb clipped left on \(vp.name)")
            XCTAssertLessThanOrEqual(orbController.position.x + orbR, Double(vp.width), "Orb clipped right on \(vp.name)")
            XCTAssertGreaterThanOrEqual(orbController.position.y - orbR, Double(vp.top), "Orb in top cutout on \(vp.name)")
            XCTAssertLessThanOrEqual(orbController.position.y + orbR, Double(vp.height - vp.bottom), "Orb in gesture bar on \(vp.name)")

            orbController.openRing()
            let targets = orbController.radialTargets()
            XCTAssertEqual(targets.count, 6)
            for target in targets {
                let tr = target.diameter * 0.5
                XCTAssertGreaterThanOrEqual(target.diameter, 44.0)
                XCTAssertGreaterThanOrEqual(target.x - tr, 0)
                XCTAssertLessThanOrEqual(target.x + tr, Double(vp.width))
                XCTAssertGreaterThanOrEqual(target.y - tr, Double(vp.top))
                XCTAssertLessThanOrEqual(target.y + tr, Double(vp.height - vp.bottom))
            }

            // 2. Host SubstrateRendererView with Grid + HStack.wrapOnCompact + DashboardGrid template
            let renderer = SubstrateRendererView(
                bundle: gridBundle,
                viewportOverride: vpMetrics,
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            )
            let rendererHost = UIHostingController(rootView: renderer)
            window.rootViewController = rendererHost
            rendererHost.view.frame = window.bounds
            rendererHost.view.setNeedsLayout()
            rendererHost.view.layoutIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))

            XCTAssertTrue(collectViews(ofType: UITabBar.self, in: rendererHost.view).isEmpty)
            XCTAssertTrue(collectViews(ofType: UINavigationBar.self, in: rendererHost.view).isEmpty)
            XCTAssertGreaterThan(rendererHost.view.bounds.width, 0)
            XCTAssertGreaterThan(rendererHost.view.bounds.height, 0)

            let resolvedCols = ResponsiveLayoutResolver.resolveGridColumns(for: gridBundle.ui, viewport: vpMetrics)
            XCTAssertEqual(resolvedCols, vp.expectedCols, "Unexpected Grid column resolution on \(vp.name)")
            window.isHidden = true
            window.rootViewController = nil
        }
    }

    func testSimulatorDeviceServiceMapParityVisualMetricsAndIosRestrictions() throws {
        let mapJson = ApplePeripheralBridge.probeDeviceServiceMapJson()
        let data = try XCTUnwrap(mapJson.data(using: .utf8))
        let obj = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])

        XCTAssertEqual(obj["platform"] as? String, "ios_simulator")
        XCTAssertEqual(obj["manufacturer"] as? String, "Apple")
        XCTAssertEqual(obj["airgap_verified"] as? Bool, false)

        let totalRamMb = (obj["total_ram_mb"] as? NSNumber)?.uint64Value ?? 0
        XCTAssertGreaterThan(totalRamMb, 0)

        let screenW = (obj["screen_width_px"] as? NSNumber)?.intValue ?? 0
        let screenH = (obj["screen_height_px"] as? NSNumber)?.intValue ?? 0
        let dpi = (obj["density_dpi"] as? NSNumber)?.intValue ?? 0
        XCTAssertGreaterThan(screenW, 0)
        XCTAssertGreaterThan(screenH, 0)
        XCTAssertGreaterThanOrEqual(dpi, 160)

        let logicalW = (obj["logical_width"] as? NSNumber)?.doubleValue ?? 0
        XCTAssertGreaterThan(logicalW, 0)
        let expectedViewportClass = ViewportClass.fromWidth(logicalW).wireName
        XCTAssertEqual(obj["viewport_class"] as? String, expectedViewportClass)

        let interfaces = try XCTUnwrap(obj["interfaces"] as? [[String: Any]])
        XCTAssertEqual(interfaces.count, 12)
        var byIface: [String: [String: Any]] = [:]
        for entry in interfaces {
            if let name = entry["interface"] as? String {
                byIface[name] = entry
            }
        }
        XCTAssertEqual(byIface.count, 12)
        XCTAssertTrue((byIface["nfc_ndef"]?["platform_restriction"] as? String)?.contains("CoreNFC") == true)
        XCTAssertTrue((byIface["usb_host"]?["platform_restriction"] as? String)?.contains("MFi") == true)
        XCTAssertTrue((byIface["environment_sensors"]?["platform_restriction"] as? String)?.contains("CMAltimeter") == true)
        XCTAssertTrue((byIface["system_telemetry"]?["platform_restriction"] as? String)?.contains("Jetsam") == true)
        XCTAssertTrue((byIface["ble_gatt"]?["platform_restriction"] as? String)?.contains("CBPeripheral") == true)

        let speakerTools = try XCTUnwrap(byIface["audio_speaker"]?["mapped_tools"] as? [[String: Any]])
        XCTAssertFalse(speakerTools.isEmpty)
        let usbTools = try XCTUnwrap(byIface["usb_host"]?["mapped_tools"] as? [[String: Any]])
        XCTAssertTrue(usbTools.isEmpty)

        let voiceProbe = try XCTUnwrap(obj["voice_probe"] as? [String: Any])
        XCTAssertEqual(voiceProbe["airgap_verified"] as? Bool, false)
        XCTAssertNotNil(voiceProbe["on_device_stt_available"] as? Bool)
        XCTAssertNotNil(voiceProbe["offline_tts_voice_count"] as? Int)

        print("IOS_SIM_DEVICE_SERVICE_MAP_JSON=\(mapJson)")
    }

    @MainActor
    func testSimulatorDualScalePhiMascotSixStatesLightDarkAndThreePersonasRenderCleanly() {
        let styles: [(PhiMascotStyle, CGFloat)] = [(.hero, 164), (.compact, 50)]
        let uiStyles: [UIUserInterfaceStyle] = [.dark, .light]
        var renderedStateByteSizes: [MascotExpressionState: Int] = [:]

        for uiStyle in uiStyles {
            for state in MascotExpressionState.allCases {
                let mood = PhiMood.from(expressionState: state)
                for (mascotStyle, dim) in styles {
                    let view = PhiMascotView(
                        mood: mood,
                        viseme: state == .listening ? .ai : .rest,
                        isListening: state == .listening,
                        isSpeaking: false,
                        audioLevel: state == .listening ? 0.7 : 0.0,
                        reduceMotion: true,
                        style: mascotStyle,
                        size: dim
                    )
                    .frame(width: dim + 16, height: dim + 16)
                    .background(SelfwarePalette.canvas)

                    let host = UIHostingController(rootView: view)
                    host.overrideUserInterfaceStyle = uiStyle
                    host.view.frame = CGRect(x: 0, y: 0, width: dim + 16, height: dim + 16)
                    host.view.setNeedsLayout()
                    host.view.layoutIfNeeded()

                    let renderer = UIGraphicsImageRenderer(bounds: host.view.bounds)
                    let image = renderer.image { ctx in
                        host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true)
                    }
                    let png = image.pngData() ?? Data()
                    XCTAssertGreaterThan(png.count, 512, "Expected non-empty PNG for \(state) \(mascotStyle) \(uiStyle.rawValue)")
                    if uiStyle == .dark, mascotStyle == .hero {
                        renderedStateByteSizes[state] = png.count
                    }
                }
            }

            // Render all 3 personas with PhiPersonaPickerView + PhiPersonaCaptionView
            for persona in PersonaId.allCases {
                let output = SelfwarePersonaFallback.renderCopy(
                    PersonaCopyContext(
                        personaId: persona,
                        screen: .launcher,
                        state: .idle,
                        isAirgapped: true,
                        isNeuralLive: false
                    )
                )
                let personaView = VStack(spacing: 10) {
                    PhiPersonaPickerView(selectedPersona: persona, onSelect: { _ in })
                    PhiPersonaCaptionView(output: output, style: .hero, isAirgapped: true)
                    PhiCompactOrbHintPill(output: output)
                }
                .padding(12)
                .frame(width: 340)
                .background(SelfwarePalette.canvas)

                let host = UIHostingController(rootView: personaView)
                host.overrideUserInterfaceStyle = uiStyle
                host.view.frame = CGRect(x: 0, y: 0, width: 340, height: 220)
                host.view.setNeedsLayout()
                host.view.layoutIfNeeded()

                let renderer = UIGraphicsImageRenderer(bounds: host.view.bounds)
                let png = renderer.image { _ in
                    host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true)
                }.pngData() ?? Data()
                XCTAssertGreaterThan(png.count, 1024, "Expected non-empty persona PNG for \(persona)")
            }
        }
        XCTAssertEqual(renderedStateByteSizes.count, 6)
    }

    @MainActor
    func testSimulatorRootViewPreservesSafeAreaInsetsAndRadialTargetsUnderUIHostingController() throws {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-sim-safearea-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.sim-safearea.\(UUID().uuidString)",
            account: "sim-safearea-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.destroy() }

        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )

        let orbController = FloatingPhiOrbController(enableAutomaticIdleTimers: false)
        XCTAssertEqual(orbController.viewport.safeArea, .zero)

        let rootView = SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController)
        let host = UIHostingController(rootView: rootView)
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.additionalSafeAreaInsets = UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        host.view.frame = window.bounds
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }

        XCTAssertEqual(orbController.viewport.width, 402.0, accuracy: 1.0)
        XCTAssertEqual(orbController.viewport.height, 874.0, accuracy: 1.0)
        XCTAssertGreaterThanOrEqual(orbController.viewport.safeArea.top, 59.0)
        XCTAssertGreaterThanOrEqual(orbController.viewport.safeArea.bottom, 34.0)

        let sa = orbController.viewport.safeArea
        let orbR = orbController.orbDiameter * 0.5
        let safeTop = sa.top
        let safeBottom = orbController.viewport.height - sa.bottom
        let safeLeading = sa.leading
        let safeTrailing = orbController.viewport.width - sa.trailing

        func assertOrbAndRadialTargetsInsideSafeBounds(_ label: String) {
            XCTAssertGreaterThanOrEqual(orbController.position.x - orbR, safeLeading, "Orb clipped leading (\(label))")
            XCTAssertLessThanOrEqual(orbController.position.x + orbR, safeTrailing, "Orb clipped trailing (\(label))")
            XCTAssertGreaterThanOrEqual(orbController.position.y - orbR, safeTop, "Orb clipped top (\(label))")
            XCTAssertLessThanOrEqual(orbController.position.y + orbR, safeBottom, "Orb clipped bottom (\(label))")

            let targets = orbController.radialTargets()
            XCTAssertEqual(targets.count, 6, "Expected 6 radial targets (\(label))")
            for target in targets {
                let tr = target.diameter * 0.5
                XCTAssertGreaterThanOrEqual(target.diameter, 44.0, "Target \(target.action.rawValue) < 44pt (\(label))")
                XCTAssertGreaterThanOrEqual(target.x - tr, safeLeading, "Target \(target.action.rawValue) clipped leading (\(label))")
                XCTAssertLessThanOrEqual(target.x + tr, safeTrailing, "Target \(target.action.rawValue) clipped trailing (\(label))")
                XCTAssertGreaterThanOrEqual(target.y - tr, safeTop, "Target \(target.action.rawValue) clipped top (\(label))")
                XCTAssertLessThanOrEqual(target.y + tr, safeBottom, "Target \(target.action.rawValue) clipped bottom (\(label))")
            }
        }

        orbController.beginDrag()
        orbController.updateDrag(to: CGPoint(x: 395, y: 12))
        orbController.endDrag(at: CGPoint(x: 395, y: 12))
        orbController.openRing()
        assertOrbAndRadialTargetsInsideSafeBounds("top-trailing (395, 12)")

        orbController.closeRing()
        orbController.beginDrag()
        orbController.updateDrag(to: CGPoint(x: 15, y: 865))
        orbController.endDrag(at: CGPoint(x: 15, y: 865))
        orbController.openRing()
        assertOrbAndRadialTargetsInsideSafeBounds("bottom-leading (15, 865)")
    }

    @MainActor
    private func measureHintPillSize(
        output: PersonaCopyOutput,
        maxWidth: CGFloat,
        dynamicTypeSize: DynamicTypeSize = .large
    ) -> CGSize {
        let view = PhiCompactOrbHintPill(output: output)
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            .minimumScaleFactor(0.8)
            .frame(maxWidth: maxWidth)
            .environment(\.dynamicTypeSize, dynamicTypeSize)
        let host = UIHostingController(rootView: view)
        let fitted = host.sizeThatFits(in: CGSize(width: maxWidth, height: 400))
        return fitted
    }

    @MainActor
    private func collectSubviews<T: UIView>(ofType type: T.Type, in root: UIView) -> [T] {
        var out: [T] = []
        if let match = root as? T {
            out.append(match)
        }
        for sub in root.subviews {
            out.append(contentsOf: collectSubviews(ofType: type, in: sub))
        }
        return out
    }

    @MainActor
    private func makeTestCoordinator(prefix: String) throws -> (SubstrateAppCoordinator, SelfwareCoreClient) {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "\(prefix)-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: sandboxRoot)
        }

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.\(prefix).\(UUID().uuidString)",
            account: "sim-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        return (coordinator, client)
    }

    @MainActor
    func testSimulatorHintPillSafeBoundsAndNoRadialOverlap() throws {
        let (coordinator, client) = try makeTestCoordinator(prefix: "sim-hint-pill")
        defer { client.destroy() }

        let configs: [(String, CGSize, UIEdgeInsets)] = [
            ("flagship_402x874", CGSize(width: 402, height: 874), UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)),
            ("asym_360x640", CGSize(width: 360, height: 640), UIEdgeInsets(top: 44, left: 59, bottom: 34, right: 0)),
        ]

        for (label, size, insets) in configs {
            let orbController = FloatingPhiOrbController(enableAutomaticIdleTimers: false)
            let rootView = SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController)
            let host = UIHostingController(rootView: rootView)
            let window = UIWindow(frame: CGRect(origin: .zero, size: size))
            window.rootViewController = host
            window.makeKeyAndVisible()
            host.additionalSafeAreaInsets = insets
            host.view.frame = window.bounds
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.08))
            defer {
                window.isHidden = true
                window.rootViewController = nil
            }

            for probe in [CGPoint(x: 10, y: 10), CGPoint(x: size.width - 10, y: size.height - 10)] {
                orbController.closeRing()
                orbController.endDrag(at: probe)
                orbController.openRing()
                host.view.setNeedsLayout()
                host.view.layoutIfNeeded()
                RunLoop.current.run(until: Date().addingTimeInterval(0.08))

                let effectiveInsets = host.view.safeAreaInsets
                let orbCopy = coordinator.currentPersonaCopy(screen: .orbCompact)
                let placement = PhiCompactOrbHintLayout.resolvePlacement(
                    viewport: orbController.viewport,
                    orbCenter: orbController.displayedCenter(),
                    orbDiameter: orbController.orbDiameter,
                    radialTargets: orbController.radialTargets()
                )
                let pillSize = measureHintPillSize(output: orbCopy, maxWidth: placement.maxWidth)
                let pillFrame = CGRect(
                    x: placement.centerX - pillSize.width * 0.5,
                    y: placement.centerY - pillSize.height * 0.5,
                    width: pillSize.width,
                    height: pillSize.height
                )

                XCTAssertGreaterThan(pillSize.width, 40.0)
                XCTAssertGreaterThan(pillSize.height, 16.0)
                XCTAssertGreaterThanOrEqual(pillFrame.minX, effectiveInsets.left - 0.5, "Pill breached leading on \(label)")
                XCTAssertLessThanOrEqual(pillFrame.maxX, size.width - effectiveInsets.right + 0.5, "Pill breached trailing on \(label)")
                XCTAssertGreaterThanOrEqual(pillFrame.minY, effectiveInsets.top - 0.5, "Pill breached top on \(label)")
                XCTAssertLessThanOrEqual(pillFrame.maxY, size.height - effectiveInsets.bottom + 0.5, "Pill breached bottom on \(label)")

                // Zero 2D overlap against orb and all 6 radial targets.
                let orbCenter = orbController.displayedCenter()
                let orbR = CGFloat(orbController.orbDiameter * 0.5)
                let orbClosestX = min(max(orbCenter.x, pillFrame.minX), pillFrame.maxX)
                let orbClosestY = min(max(orbCenter.y, pillFrame.minY), pillFrame.maxY)
                XCTAssertGreaterThanOrEqual(hypot(orbCenter.x - orbClosestX, orbCenter.y - orbClosestY), orbR - 1.0, "Pill overlaps orb on \(label)")

                for target in orbController.radialTargets() {
                    let tr = CGFloat(target.diameter * 0.5)
                    let closestX = min(max(CGFloat(target.x), pillFrame.minX), pillFrame.maxX)
                    let closestY = min(max(CGFloat(target.y), pillFrame.minY), pillFrame.maxY)
                    let dist = hypot(CGFloat(target.x) - closestX, CGFloat(target.y) - closestY)
                    XCTAssertGreaterThanOrEqual(dist, tr - 1.0, "Pill overlaps target circle radial_action_\(target.action.wireId) on \(label)")
                }
            }
        }
    }

    @MainActor
    func testSimulatorRtlSafeAreaAndScrollViewCutoutClearance() throws {
        let (coordinator, client) = try makeTestCoordinator(prefix: "sim-rtl")
        defer { client.destroy() }

        let rtlBundle = MicroAppBundle(
            appId: "sim-rtl-test",
            name: "RTL Cutout Probe",
            version: 1,
            summary: "Verify RTL safe-area and ScrollView clearance",
            ui: UiNode(
                id: "rtl_stack",
                kind: .vStack,
                spacing: 12,
                children: [
                    UiNode(id: "rtl_card", kind: .card, title: "RTL Card", children: [
                        UiNode(id: "rtl_input", kind: .textInput, title: "Notes", placeholder: "Type note")
                    ]),
                    UiNode(id: "rtl_btn", kind: .button, title: "Save", action: "save"),
                ]
            )
        )
        coordinator.apps = [rtlBundle]
        coordinator.activeAppId = rtlBundle.appId

        let orbController = FloatingPhiOrbController(enableAutomaticIdleTimers: false)
        let rootView = SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController)
            .environment(\.layoutDirection, .rightToLeft)
        let host = UIHostingController(rootView: rootView)
        let size = CGSize(width: 874, height: 402)
        let window = UIWindow(frame: CGRect(origin: .zero, size: size))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.additionalSafeAreaInsets = UIEdgeInsets(top: 59, left: 44, bottom: 34, right: 0)
        host.view.frame = window.bounds
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.15))
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }

        // Under RTL, physical left=44 maps to safeArea.trailing=44, leading=0.
        // Note: UIWindow on iPhone 17 Pro also contributes hardware top/bottom insets beneath additionalSafeAreaInsets.
        let effectiveSafeInsets = host.view.safeAreaInsets
        XCTAssertGreaterThanOrEqual(effectiveSafeInsets.top, 59.0)
        XCTAssertGreaterThanOrEqual(effectiveSafeInsets.bottom, 34.0)
        XCTAssertEqual(effectiveSafeInsets.left, 44.0, accuracy: 1.0)
        XCTAssertEqual(orbController.viewport.safeArea.top, Double(effectiveSafeInsets.top), accuracy: 1.0)
        XCTAssertEqual(orbController.viewport.safeArea.bottom, Double(effectiveSafeInsets.bottom), accuracy: 1.0)
        XCTAssertEqual(orbController.viewport.safeArea.leading, 0.0, accuracy: 1.0)
        XCTAssertEqual(orbController.viewport.safeArea.trailing, 44.0, accuracy: 1.0)

        // Snap orb to trailing edge (mirrored to physical left in RTL) and open radial ring.
        orbController.endDrag(at: CGPoint(x: 860, y: 201))
        orbController.openRing()
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))

        let orbR = orbController.orbDiameter * 0.5
        let mirroredOrbMinX = Double(size.width) - orbController.position.x - orbR
        XCTAssertGreaterThanOrEqual(mirroredOrbMinX, 44.0 - 0.5, "RTL mirrored orb breached physical left=44 cutout")

        for target in orbController.radialTargets() {
            let tr = target.diameter * 0.5
            let mirroredMinX = Double(size.width) - target.x - tr
            XCTAssertGreaterThanOrEqual(mirroredMinX, 44.0 - 0.5, "RTL mirrored radial_action_\(target.action.wireId) breached physical left=44 cutout")
        }

        // Verify SubstrateRendererView ScrollView and UITextField content stay >= 44pt clear of physical left cutout.
        let scrollViews = collectSubviews(ofType: UIScrollView.self, in: host.view)
        XCTAssertFalse(scrollViews.isEmpty, "Expected rendered UIScrollView in RTL SubstrateRootView")
        let textFields = collectSubviews(ofType: UITextField.self, in: host.view)
        XCTAssertFalse(textFields.isEmpty, "Expected rendered UITextField inside ScrollView")
        for tf in textFields {
            let frameInWin = tf.convert(tf.bounds, to: window)
            XCTAssertGreaterThanOrEqual(frameInWin.minX, 44.0 - 0.5, "RTL ScrollView UITextField \(frameInWin) breached physical left=44 cutout")
        }
    }

    @MainActor
    func testSimulatorDynamicTypeAccessibility5HintPillAndStreamingMorphBanner() throws {
        let (coordinator, client) = try makeTestCoordinator(prefix: "sim-ax5")
        defer { client.destroy() }

        // 1. PhiCompactOrbHintPill under Dynamic Type .accessibility5 stays inside [effectiveInsets.top, height - effectiveInsets.bottom]
        for (label, size) in [("flagship_402x874", CGSize(width: 402, height: 874)), ("compact_360x640", CGSize(width: 360, height: 640))] {
            let orbController = FloatingPhiOrbController(enableAutomaticIdleTimers: false)
            let rootView = SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController)
                .environment(\.dynamicTypeSize, .accessibility5)
            let host = UIHostingController(rootView: rootView)
            let window = UIWindow(frame: CGRect(origin: .zero, size: size))
            window.rootViewController = host
            window.makeKeyAndVisible()
            host.additionalSafeAreaInsets = UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
            host.view.frame = window.bounds
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.08))
            defer {
                window.isHidden = true
                window.rootViewController = nil
            }

            let effectiveInsets = host.view.safeAreaInsets
            XCTAssertGreaterThanOrEqual(effectiveInsets.top, 59.0)
            XCTAssertGreaterThanOrEqual(effectiveInsets.bottom, 34.0)

            for probe in [CGPoint(x: 10, y: 10), CGPoint(x: size.width - 10, y: size.height - 10)] {
                orbController.closeRing()
                orbController.endDrag(at: probe)
                orbController.openRing()

                let orbCopy = coordinator.currentPersonaCopy(screen: .orbCompact)
                let placement = PhiCompactOrbHintLayout.resolvePlacement(
                    viewport: orbController.viewport,
                    orbCenter: orbController.displayedCenter(),
                    orbDiameter: orbController.orbDiameter,
                    radialTargets: orbController.radialTargets()
                )
                let pillSize = measureHintPillSize(
                    output: orbCopy,
                    maxWidth: placement.maxWidth,
                    dynamicTypeSize: .accessibility5
                )
                let pillFrame = CGRect(
                    x: placement.centerX - pillSize.width * 0.5,
                    y: placement.centerY - pillSize.height * 0.5,
                    width: pillSize.width,
                    height: pillSize.height
                )
                XCTAssertGreaterThanOrEqual(pillFrame.minY, effectiveInsets.top - 0.5, "AX5 pill \(pillFrame) clipped top safe area on \(label)")
                XCTAssertLessThanOrEqual(pillFrame.maxY, size.height - effectiveInsets.bottom + 0.5, "AX5 pill \(pillFrame) clipped bottom safe area on \(label)")
            }
        }

        // 2. streamingMorphBanner under Dynamic Type .accessibility5 stays bounded (< 260pt at 375x667)
        coordinator.isMorphing = true
        coordinator.morphPrompt = "Become a private migraine tracker"
        coordinator.lastReusedPrefixTokens = 256
        coordinator.streamedTokenCount = 148
        coordinator.kvReusePulseActive = true

        let orbController = FloatingPhiOrbController(enableAutomaticIdleTimers: false)
        let rootView = SelfwareSubstrateRootView(coordinator: coordinator, orbController: orbController)
            .environment(\.dynamicTypeSize, .accessibility5)
        let host = UIHostingController(rootView: rootView)
        let size = CGSize(width: 375, height: 667)
        let window = UIWindow(frame: CGRect(origin: .zero, size: size))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.additionalSafeAreaInsets = UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        host.view.frame = window.bounds
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }

        // In SubstrateRootView's VStack(spacing: 0), streamingMorphBanner sits directly above heroVoiceMorphCanvas's UIScrollView.
        let scrollView = try XCTUnwrap(
            collectSubviews(ofType: UIScrollView.self, in: host.view).first,
            "Expected UIScrollView below streamingMorphBanner"
        )
        let scrollFrame = scrollView.convert(scrollView.bounds, to: window)
        let bannerHeight = scrollFrame.minY - host.view.safeAreaInsets.top
        XCTAssertGreaterThan(bannerHeight, 20.0, "Expected visible streamingMorphBanner height above ScrollView")
        XCTAssertLessThan(bannerHeight, 260.0, "streamingMorphBanner inflated to \(bannerHeight)pt at AX5 on 375x667")
    }
    #endif

    @MainActor
    func testSimulatorLayeredAudioPerformanceAndTelemetryChecks() throws {
        // 1. Audio / STT / TTS readiness on simulator (honest local limits + 0 B egress)
        let voiceData = Data(ApplePeripheralBridge.probeVoiceReadinessJson().utf8)
        let voiceObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: voiceData) as? [String: Any])
        XCTAssertEqual(voiceObj["airgap_verified"] as? Bool, false)
        XCTAssertNotNil(voiceObj["on_device_stt_available"] as? Bool)
        XCTAssertNotNil(voiceObj["offline_tts_voice_count"] as? Int)

        // 2. Telemetry & Simulator Jetsam gating
        let telData = Data(ApplePeripheralBridge.readSystemTelemetryJson().utf8)
        let telObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: telData) as? [String: Any])
        let payload = try XCTUnwrap(telObj["payload"] as? [String: Any])
        XCTAssertEqual(payload["is_simulator"] as? Bool, true)
        XCTAssertEqual(payload["runtime_environment"] as? String, "ios_simulator")
        XCTAssertEqual(payload["jetsam_gate_eligible"] as? Bool, false)
        XCTAssertEqual((payload["cloud_egress_bytes"] as? NSNumber)?.uint64Value, 0)

        let gate = ModelBenchmarkRecord.evaluateIosJetsamFeasibility(
            requiredRamMb: 450,
            jetsamAvailableRamMb: nil,
            isSimulator: true,
            runtimeEnvironment: "ios_simulator"
        )
        XCTAssertFalse(gate.fits)
        XCTAssertEqual(gate.status, .unsupported)

        // 3. Rust FFI + Energy snapshot + BenchmarkModel preflight on simulator -> unsupported + 0 B egress
        let (coordinator, client) = try makeTestCoordinator(prefix: "sim-layered")
        defer { client.destroy() }
        _ = coordinator

        let payloadJsonData = try JSONSerialization.data(withJSONObject: payload)
        let payloadJsonStr = try XCTUnwrap(String(data: payloadJsonData, encoding: .utf8))
        let recEnergyStr = try client.recordEnergySnapshot(snapshotJson: payloadJsonStr)
        let recEnergyObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(recEnergyStr.utf8)) as? [String: Any])
        XCTAssertEqual(recEnergyObj["ok"] as? Bool, true)

        let benchReq: [String: Any] = [
            "model_id": "functiongemma-270m-it",
            "device_model": ApplePeripheralBridge.probeHardwareModelIdentifier(),
            "platform": "ios_simulator",
            "total_ram_mb": ProcessInfo.processInfo.physicalMemory / (1024 * 1024),
            "context_len": 2048,
            "pre_energy": payload,
        ]
        let benchReqStr = try XCTUnwrap(String(data: JSONSerialization.data(withJSONObject: benchReq), encoding: .utf8))
        let benchRec = try client.benchmarkModel(requestJson: benchReqStr)
        XCTAssertEqual(benchRec.status, .unsupported)
        XCTAssertNil(benchRec.prefillTps)
        XCTAssertNil(benchRec.decodeTps)
        XCTAssertEqual(benchRec.cloudEgressBytes, 0)

        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertTrue(ledger.airGapLocked)
    }

    @MainActor
    func testSimulatorSocialAirlockAndPqIdentityFips203Fips204EndToEnd() throws {
        let (_, client1) = try makeTestCoordinator(prefix: "sim-pq-dev1")
        let (_, client2) = try makeTestCoordinator(prefix: "sim-pq-dev2")
        defer {
            client1.destroy()
            client2.destroy()
        }

        // 1. Sacred-Space Social Airlock: Tier 1 blocks BIP-39 & allows clean share with 0 B cloud egress.
        let blocked = try client1.prepareOutboundShare(
            OutboundShareRequestModel(
                text: "abandon ability able about above absent absorb abstract absurd abuse access accident"
            )
        )
        XCTAssertFalse(blocked.allowed)
        XCTAssertEqual(blocked.cloud_bytes_sent, 0)

        let bridge = SocialAirlockBridge()
        XCTAssertTrue(bridge.isEphemeralHardened)
        let (cleanReceipt, vc) = try bridge.makeActivityViewController(
            client: client1,
            request: OutboundShareRequestModel(text: "Calm offline timer built with Selfware!")
        )
        XCTAssertTrue(cleanReceipt.allowed)
        XCTAssertEqual(cleanReceipt.cloud_bytes_sent, 0)
        XCTAssertNotNil(vc)

        // 2. Audited NIST FIPS 203 (ML-KEM-768) + FIPS 204 (ML-DSA-65) Identity & swpq1... Recovery.
        let posture = SelfwareKeychainVaultKey.probeHardwareRootPosture()
        XCTAssertTrue(posture.isSimulator)
        XCTAssertFalse(posture.secureEnclaveAvailable)

        let id1 = try client1.getOrCreatePqIdentity()
        XCTAssertTrue(id1.created)
        XCTAssertEqual(id1.identity.kem_public_key_bytes, 1184)
        XCTAssertEqual(id1.identity.dsa_public_key_bytes, 1952)
        XCTAssertEqual(id1.identity.cloud_bytes_sent, 0)

        XCTAssertNil(client1.biometricProofSigner)
        XCTAssertNil(client2.biometricProofSigner)
        XCTAssertThrowsError(try client1.signPqChallenge(message: "ios-sim-challenge", context: "selfware-sim")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try client1.exportPqRecoveryKey()) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        #if DEBUG
        _ = try client1.enrollBiometricP256Key()
        _ = try client2.enrollBiometricP256Key()
        #endif

        let proof = try client1.signPqChallenge(message: "ios-sim-challenge", context: "selfware-sim")
        XCTAssertEqual(proof.signature_bytes, 3309)
        XCTAssertTrue(
            try SelfwareSubstrateClient.verifyPqSignature(
                verifyingKeyHex: proof.verifying_key_hex,
                message: "ios-sim-challenge",
                context: "selfware-sim",
                signatureHex: proof.signature_hex
            )
        )

        let exp = try client1.exportPqRecoveryKey()
        XCTAssertTrue(exp.recovery_key_swpq1.hasPrefix("swpq1"))
        let env = try client1.sealPqPortableBackup(plaintext: "{\"sim\":\"ok\"}", aadLabel: "sim-v2")
        XCTAssertEqual(env.magic, "SWMV")
        XCTAssertEqual(env.version, 2)

        let rec = try client2.recoverPqIdentity(swpq1Key: exp.recovery_key_swpq1)
        XCTAssertEqual(rec, id1.identity)
        let opened = try client2.openPqPortableBackup(env)
        XCTAssertEqual(opened, "{\"sim\":\"ok\"}")

        let shred = try client1.shredPqIdentity(alsoDeletePlatformKeys: false)
        XCTAssertTrue(shred.ok)
        XCTAssertTrue(shred.ram_zeroized)
        XCTAssertEqual(shred.cloud_bytes_sent, 0)
    }

    func testSimulatorLiveTurboQuantKvSwitchingHardwareProbeAndCapabilityPrompts() throws {
        let fm = FileManager.default
        let dir = fm.temporaryDirectory
            .appendingPathComponent("selfware-sim-tq-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = dir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = dir.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: dir) }

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.sim-tq.\(UUID().uuidString)",
            account: "sim-tq-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        defer { client.destroy() }

        // 1. Live iOS Simulator hardware probe must decode nested Rust hardware + available RAM.
        let probe = try client.probeDevice()
        XCTAssertGreaterThan(probe.totalRamBytes, 512 * 1024 * 1024)
        XCTAssertGreaterThan(probe.availableRamBytes, 0)
        XCTAssertLessThanOrEqual(probe.availableRamBytes, probe.totalRamBytes)
        let hw = try XCTUnwrap(probe.hardware)
        XCTAssertGreaterThanOrEqual(hw.perfCpuCores, 1)
        XCTAssertLessThanOrEqual(hw.perfCpuCores, hw.cpuCores)
        XCTAssertGreaterThanOrEqual(hw.pageSizeBytes, 4096)
        XCTAssertFalse(hw.cpuIsa.isEmpty)

        // 2. Live C-ABI TurboQuantK3V2 + QJL KV precision switch on iOS XCFramework slice.
        let tq = try client.setKvPrecision(.turboQuantK3V2)
        XCTAssertTrue(tq.ok)
        XCTAssertEqual(tq.kvPrecision, .turboQuantK3V2)
        XCTAssertEqual(tq.kvPrecisionCli, "turboquant_k3v2")
        XCTAssertTrue(tq.overrideActive)
        XCTAssertGreaterThan(tq.compressionVsF16, 5.5)
        XCTAssertGreaterThan(tq.compressionVsF32, 11.0)
        XCTAssertEqual(tq.cloudEgressBytes, 0)

        let probeAfterTq = try client.probeDevice()
        XCTAssertEqual(probeAfterTq.recommendedKvPrecision, .turboQuantK3V2)

        let autoReset = try client.setKvPrecision(.auto)
        XCTAssertTrue(autoReset.ok)
        XCTAssertFalse(autoReset.overrideActive)
        XCTAssertThrowsError(try client.setKvPrecisionJson("invalid_precision"))

        // 3. Live capability-tiered iOS prompt generation with iOS peripheral restrictions.
        let iosSimMap = """
        {
          "device_id": "iphone-17-pro-sim",
          "device_model": "iPhone 17 Pro",
          "platform": "ios_simulator",
          "os_version": "26.5",
          "total_ram_mb": 11721,
          "screen_width_px": 1206,
          "screen_height_px": 2622,
          "density_dpi": 460,
          "interfaces": [
            {"interface": "nfc_ndef", "status": "hardware_absent", "observed_source": "Simulator", "platform_restriction": "CoreNFC foreground modal sheet only on physical iPhone", "mapped_tools": []},
            {"interface": "usb_host", "status": "hardware_absent", "observed_source": "Simulator", "platform_restriction": "No generic USB-OTG on iOS", "mapped_tools": []}
          ],
          "seeker_specific": []
        }
        """
        let budget = try client.buildCapabilityPrompt(
            deviceServiceMapJson: iosSimMap,
            appId: "sim_bp_log"
        )
        XCTAssertEqual(budget.cloudEgressBytes, 0)
        XCTAssertTrue(
            ["tier0_constrained_4gb", "tier1_balanced_8gb", "tier2_flagship_12gb_plus"].contains(budget.tier),
            "Unexpected capability tier: \(budget.tier)"
        )
        XCTAssertTrue(
            [KvPrecision.rotatedQ4_0, KvPrecision.turboQuantK3V2].contains(budget.kvPrecision),
            "Unexpected tier KV precision: \(budget.kvPrecision)"
        )
        XCTAssertGreaterThan(budget.maxContextTokens, 0)
        XCTAssertGreaterThan(budget.maxBuilderTokens, 0)
        XCTAssertGreaterThan(budget.maxWidgets, 0)
        XCTAssertTrue(budget.routerSystemPrompt.contains("0 B cloud egress"))
        XCTAssertTrue(budget.routerSystemPrompt.contains("Active app_id=sim_bp_log."))
        if budget.tier == "tier0_constrained_4gb" {
            // Under tight CI runner free-RAM / thermal throttling, Tier 0 emits the compact single-line
            // builder prompt while `buildDevicePrompt` always emits the full iOS peripheral baseline.
            XCTAssertTrue(budget.builderSystemPrompt.contains("compact Tier 0"))
            XCTAssertTrue(budget.builderSystemPrompt.contains("ForbidNetworkEgress"))
        } else {
            XCTAssertTrue(budget.builderSystemPrompt.contains("CoreNFC"))
        }
        let devicePrompt = try client.buildDevicePrompt(
            capabilityMapJson: iosSimMap,
            appId: "sim_bp_log"
        )
        XCTAssertEqual(devicePrompt.cloudEgressBytes, 0)
        XCTAssertTrue(devicePrompt.prompt.contains("CoreNFC"))

        // 4. Verify 0 B cloud egress invariant after full probe + KV switch + prompt build.
        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
    }

    func testSimulatorForceLinkedDynamicFfiSymbolsAllResolve() {
        let retained = SelfwareDynamicFfiSymbols.retainLinkedCAbiSymbols()
        XCTAssertEqual(retained, 9, "Static symbol retention table must retain all 9 dlsym C99 exports")
        let probed = SelfwareDynamicFfiSymbols.probedSymbolNames()
        XCTAssertEqual(probed.count, 9)
        for (symbolName, isResolved) in probed {
            XCTAssertTrue(isResolved, "Expected force-linked dlsym C99 symbol '\(symbolName)' to resolve")
        }
        XCTAssertTrue(
            SelfwareDynamicFfiSymbols.verifyAllLinkedSymbolsResolved(),
            "All dlsym-probed sw_mobile_* symbols must resolve at runtime"
        )
    }
}
