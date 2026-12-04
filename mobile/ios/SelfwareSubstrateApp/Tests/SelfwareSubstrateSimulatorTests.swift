import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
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

        // 7. Assert zero cloud egress and Air-Gap Hard Lock via live Rust Privacy Ledger
        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
        XCTAssertEqual(ledger.lanBytesSent, 0)
        XCTAssertTrue(ledger.airGapLocked)
        XCTAssertEqual(ledger.privacyMode, .sovereignDeviceOnly)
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

    func testSimulatorAll24WidgetsDecodeCleanly() throws {
        let json = """
        {
          "app_id": "sim-all-24-widgets",
          "name": "All 24 Widgets Verification",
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
              { "id": "tb", "type": "Table", "title": "Grid", "columns": ["A", "B"], "rows": [["1", "2"]] },
              { "id": "tm", "type": "Timer", "title": "Focus", "duration_seconds": 60 },
              { "id": "vp", "type": "VoicePromptButton", "title": "Ask Phi", "prompt": "Add chart" }
            ]
          }
        }
        """

        let bundle = try JSONDecoder().decode(
            MicroAppBundle.self,
            from: XCTUnwrap(json.data(using: .utf8))
        )
        let decodedKinds = bundle.ui.distinctKinds()
        XCTAssertEqual(decodedKinds.count, 24)
        XCTAssertEqual(decodedKinds, Set(UiNodeKind.allCases))
    }
}
