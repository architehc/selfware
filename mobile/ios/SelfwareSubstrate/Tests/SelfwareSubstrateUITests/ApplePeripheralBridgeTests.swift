import CoreLocation
import CoreMedia
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import XCTest

final class ApplePeripheralBridgeTests: XCTestCase {

    // MARK: - Helpers

    private func makeLiveClient() throws -> (client: SelfwareCoreClient, sandboxRoot: URL) {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-peripherals-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.peripherals-tests.\(UUID().uuidString)",
            account: "peripherals-aes256-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        addTeardownBlock {
            client.destroy()
            try? fm.removeItem(at: sandboxRoot)
        }
        return (client, sandboxRoot)
    }

    private func parseJsonObject(_ json: String) throws -> [String: Any] {
        let data = try XCTUnwrap(json.data(using: .utf8), "Expected valid UTF-8 JSON")
        let obj = try JSONSerialization.jsonObject(with: data)
        return try XCTUnwrap(obj as? [String: Any], "Expected JSON object, got: \(json)")
    }

    private func measureSwiftOp(
        name: String,
        iterations: Int,
        warmup: Int = 10,
        body: (Int) throws -> Void
    ) throws -> [String: Any] {
        for i in 0..<warmup {
            try body(i)
        }
        var samplesNs: [Double] = []
        samplesNs.reserveCapacity(iterations)
        let totalStart = DispatchTime.now().uptimeNanoseconds
        for i in 0..<iterations {
            let start = DispatchTime.now().uptimeNanoseconds
            try body(i)
            let end = DispatchTime.now().uptimeNanoseconds
            samplesNs.append(Double(end >= start ? (end - start) : 0))
        }
        let totalEnd = DispatchTime.now().uptimeNanoseconds
        let totalNs = Double(totalEnd >= totalStart ? (totalEnd - totalStart) : 0)
        samplesNs.sort()
        func percentile(_ p: Double) -> Double {
            guard !samplesNs.isEmpty else { return 0.0 }
            let idx = min(max(Int((Double(samplesNs.count - 1) * p).rounded()), 0), samplesNs.count - 1)
            return samplesNs[idx]
        }
        let meanNs = iterations > 0 ? totalNs / Double(iterations) : 0.0
        let opsPerSec = meanNs > 0.0 ? 1_000_000_000.0 / meanNs : 0.0
        return [
            "name": name,
            "iterations": iterations,
            "mean_ns": meanNs,
            "p50_ns": percentile(0.50),
            "p95_ns": percentile(0.95),
            "p99_ns": percentile(0.99),
            "ops_per_sec": opsPerSec,
            "total_us": totalNs / 1_000.0,
        ]
    }

    // MARK: - 1. 12-Interface Probe Inventory & Pure Bridge Helpers

    func testTwelveInterfaceProbeInventoryDeserializesCleanlyViaRustFfi() throws {
        let (client, _) = try makeLiveClient()

        let inventoryJson = ApplePeripheralBridge.probeInventoryJson()
        let inventoryObj = try parseJsonObject(inventoryJson)
        XCTAssertEqual(inventoryObj["airgap_verified"] as? Bool, false)
        let rawInterfaces = try XCTUnwrap(inventoryObj["interfaces"] as? [[String: Any]])
        XCTAssertEqual(rawInterfaces.count, 12)
        let reportedNames = Set(rawInterfaces.compactMap { $0["interface"] as? String })
        XCTAssertEqual(reportedNames, Set(ApplePeripheralBridge.allInterfaces))

        // Sync directly into live Rust C-FFI `sw_mobile_peripherals_update_inventory`
        let syncJson = try client.updatePeripheralInventory(json: inventoryJson)
        let syncObj = try parseJsonObject(syncJson)
        XCTAssertEqual(syncObj["ok"] as? Bool, true, "Rust inventory sync failed: \(syncJson)")
        XCTAssertEqual(syncObj["interfaces_reported"] as? Int, 12)
        XCTAssertEqual(syncObj["airgap_verified"] as? Bool, false)
        let available = try XCTUnwrap(syncObj["available_interfaces"] as? [String])
        XCTAssertTrue(available.contains("system_telemetry"))

        // Verify BLE UUID canonicalizer parity with Rust & Android
        XCTAssertEqual(
            ApplePeripheralBridge.canonicalizeBleUuid("180d"),
            "0000180D-0000-1000-8000-00805F9B34FB"
        )
        XCTAssertEqual(
            ApplePeripheralBridge.canonicalizeBleUuid("0x2A37"),
            "00002A37-0000-1000-8000-00805F9B34FB"
        )
        XCTAssertEqual(
            ApplePeripheralBridge.canonicalizeBleUuid("6e400001-b5a3-f393-e0a9-e50e24dcca9e"),
            "6E400001-B5A3-F393-E0A9-E50E24DCCA9E"
        )
        XCTAssertNil(ApplePeripheralBridge.canonicalizeBleUuid("not-a-uuid"))

        // Verify zero-PII opaque SHA-256 BLE handle parity (`ble_<16hex>`)
        let idA = ApplePeripheralBridge.hashOpaqueDeviceId("aa:bb:cc:dd:ee:ff")
        let idB = ApplePeripheralBridge.hashOpaqueDeviceId("  AA:BB:CC:DD:EE:FF ")
        XCTAssertEqual(idA, idB)
        XCTAssertTrue(idA.hasPrefix("ble_"))
        XCTAssertEqual(idA.count, 20)
        XCTAssertFalse(idA.contains("AABB"))

        // Verify local system telemetry & safe haptic invocation
        let telemetryObj = try parseJsonObject(ApplePeripheralBridge.readSystemTelemetryJson())
        XCTAssertEqual(telemetryObj["ok"] as? Bool, true)
        XCTAssertEqual(telemetryObj["interface"] as? String, "system_telemetry")
        XCTAssertEqual(telemetryObj["airgap_verified"] as? Bool, false)
        let telPayload = try XCTUnwrap(telemetryObj["payload"] as? [String: Any])
        XCTAssertGreaterThan((telPayload["total_ram_mb"] as? NSNumber)?.uint64Value ?? 0, 0)
        XCTAssertEqual((telPayload["network_egress_bytes"] as? NSNumber)?.intValue, 0)

        let hapticObj = try parseJsonObject(
            ApplePeripheralBridge.triggerHapticJson(pattern: "success_pulse", intensity: 0.9, durationMs: 60)
        )
        XCTAssertEqual(hapticObj["ok"] as? Bool, true)
        XCTAssertEqual(hapticObj["interface"] as? String, "haptics")
        XCTAssertEqual(hapticObj["airgap_verified"] as? Bool, false)
    }

    // MARK: - 2. Zero-Trust Deny-by-Default, Anti-Covert Block, Kill-Switch & Audit

    func testZeroTrustGrantLifecycleAntiCovertBlockPanicKillSwitchAndAuditLedger() throws {
        let (client, _) = try makeLiveClient()
        let baseMs: UInt64 = 1_765_000_000_000

        // Sync inventory first so audit ledger also captures it.
        _ = try client.updatePeripheralInventory(json: ApplePeripheralBridge.probeInventoryJson())

        let bleScanHeartRateCmd = """
        {"cmd":"ble_scan","service_uuids":["180D"],"timeout_ms":2000}
        """
        let bleScanBatteryCmd = """
        {"cmd":"ble_scan","service_uuids":["180F"],"timeout_ms":2000}
        """
        let telemetryCmd = """
        {"cmd":"read_system_telemetry"}
        """
        let cameraTorchCmd = """
        {"cmd":"camera_torch","enabled":true}
        """

        // 1. Deny-by-default before any grant
        let deniedDefault = try parseJsonObject(
            try client.authorizePeripheralCommand(
                appId: "heart_monitor",
                commandJson: bleScanHeartRateCmd,
                nowMs: baseMs,
                isForeground: true,
                usbVid: -1
            )
        )
        XCTAssertEqual(deniedDefault["ok"] as? Bool, true)
        XCTAssertEqual(deniedDefault["allowed"] as? Bool, false)
        XCTAssertEqual(deniedDefault["reason"] as? String, "no_active_grant")

        // executeAuthorizedCommand MUST refuse to touch native telemetry without a grant
        let blockedExec = try parseJsonObject(
            ApplePeripheralBridge.executeAuthorizedCommand(
                client: client,
                appId: "heart_monitor",
                commandJson: telemetryCmd,
                nowMs: baseMs,
                isForeground: true
            )
        )
        XCTAssertEqual(blockedExec["ok"] as? Bool, false)
        XCTAssertEqual(blockedExec["error"] as? String, "no_active_grant")

        // 2. Unconfirmed grant MUST be rejected
        let unconfirmedGrant = """
        {
          "app_id": "heart_monitor",
          "interface": "ble_gatt",
          "scope": {"kind": "foreground_session"},
          "granted_at_ms": \(baseMs),
          "allowed_ble_services": ["180D"],
          "user_confirmed": false
        }
        """
        let rejectedGrant = try parseJsonObject(try client.authorizePeripheralGrant(json: unconfirmedGrant))
        XCTAssertEqual(rejectedGrant["ok"] as? Bool, false)
        let rejectErr = try XCTUnwrap(rejectedGrant["error"] as? String)
        XCTAssertTrue(rejectErr.contains("user_confirmation_required"), "Unexpected error: \(rejectErr)")

        // 3. Confirmed BLE grant allows 0x180D in foreground, rejects non-allowlisted 0x180F
        let confirmedBleGrant = """
        {
          "app_id": "heart_monitor",
          "interface": "ble_gatt",
          "scope": {"kind": "foreground_session"},
          "granted_at_ms": \(baseMs),
          "allowed_ble_services": ["180D"],
          "user_confirmed": true
        }
        """
        let approvedBle = try parseJsonObject(try client.authorizePeripheralGrant(json: confirmedBleGrant))
        XCTAssertEqual(approvedBle["ok"] as? Bool, true)
        XCTAssertEqual(approvedBle["active_grants"] as? Int, 1)

        let allowedHr = try parseJsonObject(
            try client.authorizePeripheralCommand(
                appId: "heart_monitor",
                commandJson: bleScanHeartRateCmd,
                nowMs: baseMs + 500,
                isForeground: true,
                usbVid: -1
            )
        )
        XCTAssertEqual(allowedHr["ok"] as? Bool, true)
        XCTAssertEqual(allowedHr["allowed"] as? Bool, true)
        XCTAssertEqual(allowedHr["reason"] as? String, "access_granted")

        let deniedBattery = try parseJsonObject(
            try client.authorizePeripheralCommand(
                appId: "heart_monitor",
                commandJson: bleScanBatteryCmd,
                nowMs: baseMs + 600,
                isForeground: true,
                usbVid: -1
            )
        )
        XCTAssertEqual(deniedBattery["ok"] as? Bool, true)
        XCTAssertEqual(deniedBattery["allowed"] as? Bool, false)
        XCTAssertEqual(deniedBattery["reason"] as? String, "ble_service_not_allowlisted")

        // 4. Background covert-access block (both ForegroundSession BLE and PinnedMicroApp Camera)
        let bgBlockedBle = try parseJsonObject(
            try client.authorizePeripheralCommand(
                appId: "heart_monitor",
                commandJson: bleScanHeartRateCmd,
                nowMs: baseMs + 700,
                isForeground: false,
                usbVid: -1
            )
        )
        XCTAssertEqual(bgBlockedBle["allowed"] as? Bool, false)
        XCTAssertEqual(bgBlockedBle["reason"] as? String, "background_covert_blocked")

        let confirmedCameraGrant = """
        {
          "app_id": "heart_monitor",
          "interface": "camera_optical",
          "scope": {"kind": "pinned_micro_app", "max_ttl_secs": 300},
          "granted_at_ms": \(baseMs),
          "user_confirmed": true
        }
        """
        let approvedCamera = try parseJsonObject(try client.authorizePeripheralGrant(json: confirmedCameraGrant))
        XCTAssertEqual(approvedCamera["ok"] as? Bool, true)

        let bgBlockedCam = try parseJsonObject(
            try client.authorizePeripheralCommand(
                appId: "heart_monitor",
                commandJson: cameraTorchCmd,
                nowMs: baseMs + 800,
                isForeground: false,
                usbVid: -1
            )
        )
        XCTAssertEqual(bgBlockedCam["allowed"] as? Bool, false)
        XCTAssertEqual(bgBlockedCam["reason"] as? String, "background_covert_blocked")

        // 5. Confirmed system_telemetry grant allows end-to-end `executeAuthorizedCommand`
        let confirmedTelemetryGrant = """
        {
          "app_id": "heart_monitor",
          "interface": "system_telemetry",
          "scope": {"kind": "foreground_session"},
          "granted_at_ms": \(baseMs),
          "user_confirmed": true
        }
        """
        let approvedTel = try parseJsonObject(try client.authorizePeripheralGrant(json: confirmedTelemetryGrant))
        XCTAssertEqual(approvedTel["ok"] as? Bool, true)

        let allowedExec = try parseJsonObject(
            ApplePeripheralBridge.executeAuthorizedCommand(
                client: client,
                appId: "heart_monitor",
                commandJson: telemetryCmd,
                nowMs: baseMs + 900,
                isForeground: true
            )
        )
        XCTAssertEqual(allowedExec["ok"] as? Bool, true)
        XCTAssertEqual(allowedExec["interface"] as? String, "system_telemetry")
        XCTAssertEqual(allowedExec["airgap_verified"] as? Bool, false)
        let telPayload = try XCTUnwrap(allowedExec["payload"] as? [String: Any])
        XCTAssertGreaterThan((telPayload["total_ram_mb"] as? NSNumber)?.uint64Value ?? 0, 0)

        // 6. Instant panic kill-switch (`appId: nil`) revokes ALL grants immediately
        let panicResult = try parseJsonObject(try client.revokePeripherals(appId: nil))
        XCTAssertEqual(panicResult["ok"] as? Bool, true)
        XCTAssertEqual(panicResult["panic_kill_switch"] as? Bool, true)
        XCTAssertEqual(panicResult["revoked_count"] as? Int, 3)
        XCTAssertEqual(panicResult["remaining_grants"] as? Int, 0)

        // Immediately denied after kill-switch
        let deniedAfterKill = try parseJsonObject(
            try client.authorizePeripheralCommand(
                appId: "heart_monitor",
                commandJson: bleScanHeartRateCmd,
                nowMs: baseMs + 1_000,
                isForeground: true,
                usbVid: -1
            )
        )
        XCTAssertEqual(deniedAfterKill["allowed"] as? Bool, false)
        XCTAssertEqual(deniedAfterKill["reason"] as? String, "no_active_grant")

        // 7. Verify bounded zero-PII audit ledger
        let auditObj = try parseJsonObject(try client.peripheralAuditJson())
        XCTAssertEqual(auditObj["ok"] as? Bool, true)
        XCTAssertEqual(auditObj["airgap_verified"] as? Bool, false)
        let activeGrants = try XCTUnwrap(auditObj["active_grants"] as? [[String: Any]])
        XCTAssertTrue(activeGrants.isEmpty)
        let auditEntries = try XCTUnwrap(auditObj["audit"] as? [[String: Any]])
        let reasons = Set(auditEntries.compactMap { $0["reason_code"] as? String })
        XCTAssertTrue(reasons.contains("no_active_grant"))
        XCTAssertTrue(reasons.contains("user_confirmation_required"))
        XCTAssertTrue(reasons.contains("grant_authorized"))
        XCTAssertTrue(reasons.contains("access_granted"))
        XCTAssertTrue(reasons.contains("ble_service_not_allowlisted"))
        XCTAssertTrue(reasons.contains("background_covert_blocked"))
        XCTAssertTrue(reasons.contains("panic_revoke_all"))
    }

    // MARK: - 3. Pure-Rust BLE GATT, NFC NDEF 1.0 & Prompt Recommender via Swift->C-FFI

    func testPureRustBleGattNfcNdefAndPromptRecommenderViaSwiftFfi() throws {
        let (client, _) = try makeLiveClient()

        // BLE 0x2A37 Heart Rate: flags=0x06 (8-bit BPM, contact supported + detected), bpm=0x48 (72)
        let hrObj = try parseJsonObject(
            try client.decodeBleCharacteristic(uuid: "0x2A37", payloadHex: "0648")
        )
        XCTAssertEqual(hrObj["ok"] as? Bool, true)
        XCTAssertEqual(hrObj["characteristic"] as? String, "00002A37-0000-1000-8000-00805F9B34FB")
        let hrDecoded = try XCTUnwrap(hrObj["decoded"] as? [String: Any])
        XCTAssertEqual(hrDecoded["bpm"] as? Int, 72)
        XCTAssertEqual(hrDecoded["sensor_contact_supported"] as? Bool, true)
        XCTAssertEqual(hrDecoded["sensor_contact_detected"] as? Bool, true)

        // BLE 0x2A19 Battery Level: 0x5A = 90%
        let battObj = try parseJsonObject(
            try client.decodeBleCharacteristic(uuid: "2a19", payloadHex: "5a")
        )
        XCTAssertEqual(battObj["ok"] as? Bool, true)
        let battDecoded = try XCTUnwrap(battObj["decoded"] as? [String: Any])
        XCTAssertEqual(battDecoded["battery_percent"] as? Int, 90)

        // BLE 0x2A1C Health Thermometer: 36.8 C (mantissa 368 = 0x000170, exp -1 = 0xFF)
        let tempObj = try parseJsonObject(
            try client.decodeBleCharacteristic(uuid: "0x2A1C", payloadHex: "00700100ff")
        )
        XCTAssertEqual(tempObj["ok"] as? Bool, true)
        let tempDecoded = try XCTUnwrap(tempObj["decoded"] as? [String: Any])
        XCTAssertEqual((tempDecoded["temperature_c"] as? NSNumber)?.doubleValue ?? 0.0, 36.8, accuracy: 1e-6)

        // NFC Forum NDEF 1.0 Well-Known Text ("en", "Aspirin 81mg")
        // D1 (MB|ME|SR|WellKnown) 01 (type_len=1) 0F (payload_len=15) 54 ('T') 02 (UTF-8,lang=2) 656E ("en") + "Aspirin 81mg"
        let ndefHex = "d1010f5402656e4173706972696e2038316d67"
        let ndefObj = try parseJsonObject(try client.decodeNdef(payloadHex: ndefHex))
        XCTAssertEqual(ndefObj["ok"] as? Bool, true)
        XCTAssertEqual(ndefObj["record_count"] as? Int, 1)
        let records = try XCTUnwrap(ndefObj["records"] as? [[String: Any]])
        let firstRecord = try XCTUnwrap(records.first)
        let decodedText = try XCTUnwrap(firstRecord["decoded_text"] as? [String: Any])
        XCTAssertEqual(decodedText["lang"] as? String, "en")
        XCTAssertEqual(decodedText["text"] as? String, "Aspirin 81mg")

        // Least-privilege prompt-to-capability recommender
        let recObj = try parseJsonObject(
            try client.recommendPeripherals(
                prompt: "Monitor my heart rate chest strap, tap NFC pill bottle tags, and guide breathing with haptics"
            )
        )
        XCTAssertEqual(recObj["ok"] as? Bool, true)
        let recs = try XCTUnwrap(recObj["recommendations"] as? [[String: Any]])
        let recInterfaces = Set(recs.compactMap { $0["interface"] as? String })
        XCTAssertTrue(recInterfaces.contains("ble_gatt"))
        XCTAssertTrue(recInterfaces.contains("nfc_ndef"))
        XCTAssertTrue(recInterfaces.contains("haptics"))
        XCTAssertTrue(recInterfaces.contains("audio_speaker"))

        let bleRec = try XCTUnwrap(recs.first { ($0["interface"] as? String) == "ble_gatt" })
        let suggestedBle = try XCTUnwrap(bleRec["suggested_ble_services"] as? [String])
        XCTAssertTrue(suggestedBle.contains("0000180D-0000-1000-8000-00805F9B34FB"))
    }

    // MARK: - 4. Live Swift->C-FFI + Pure-Rust Peripheral HAL Benchmark Suite

    func testLiveSwiftFfiAndPureRustPeripheralHalBenchmarks() throws {
        let (client, _) = try makeLiveClient()
        let baseMs: UInt64 = 1_765_000_000_000

        // Pure-Rust 1000-iteration peripheral HAL benchmark via C-FFI
        let rustBenchJson = try client.benchmarkPeripherals(iterations: 1000)
        let rustBenchObj = try parseJsonObject(rustBenchJson)
        XCTAssertEqual(rustBenchObj["ok"] as? Bool, true)
        let rustReport = try XCTUnwrap(rustBenchObj["report"] as? [String: Any])
        XCTAssertEqual(rustReport["airgap_verified"] as? Bool, false)
        let rustMetrics = try XCTUnwrap(rustReport["metrics"] as? [[String: Any]])
        XCTAssertEqual(rustMetrics.count, 10)

        // Authorize a BLE grant so Swift->C-FFI benchmark exercises the full hot allow path
        let grantJson = """
        {
          "app_id": "bench_vitals",
          "interface": "ble_gatt",
          "scope": {"kind": "foreground_session"},
          "granted_at_ms": \(baseMs),
          "allowed_ble_services": ["180D"],
          "user_confirmed": true
        }
        """
        let grantObj = try parseJsonObject(try client.authorizePeripheralGrant(json: grantJson))
        XCTAssertEqual(grantObj["ok"] as? Bool, true)

        let bleScanCmd = """
        {"cmd":"ble_scan","service_uuids":["180D"],"timeout_ms":1000}
        """

        let ffiAuthMetric = try measureSwiftOp(name: "swift_ffi_authorize_command", iterations: 100) { i in
            let res = try client.authorizePeripheralCommand(
                appId: "bench_vitals",
                commandJson: bleScanCmd,
                nowMs: baseMs + UInt64(i + 1),
                isForeground: true,
                usbVid: -1
            )
            XCTAssertTrue(res.contains("\"allowed\":true"))
        }

        let probeMetric = try measureSwiftOp(name: "swift_probe_inventory", iterations: 100) { _ in
            let inv = ApplePeripheralBridge.probeInventoryJson()
            XCTAssertTrue(inv.contains("\"system_telemetry\""))
        }

        let telemetryMetric = try measureSwiftOp(name: "swift_read_system_telemetry", iterations: 100) { _ in
            let tel = ApplePeripheralBridge.readSystemTelemetryJson()
            XCTAssertTrue(tel.contains("\"airgap_verified\":false"))
        }

        let combined: [String: Any] = [
            "airgap_verified": false,
            "swift_ffi_benchmarks": [ffiAuthMetric, probeMetric, telemetryMetric],
            "rust_peripheral_hal_report": rustReport,
        ]
        let combinedData = try JSONSerialization.data(withJSONObject: combined, options: [.sortedKeys])
        let combinedJson = try XCTUnwrap(String(data: combinedData, encoding: .utf8))
        print("IOS_PERIPHERALS_BENCH_JSON=\(combinedJson)")
    }

    func testSystemTelemetryReportsSimulatorAndJetsamGateKeys() throws {
        let telemetryObj = try parseJsonObject(ApplePeripheralBridge.readSystemTelemetryJson())
        XCTAssertEqual(telemetryObj["ok"] as? Bool, true)
        XCTAssertEqual(telemetryObj["interface"] as? String, "system_telemetry")
        XCTAssertEqual(telemetryObj["airgap_verified"] as? Bool, false)

        let payload = try XCTUnwrap(telemetryObj["payload"] as? [String: Any])
        let isSim = try XCTUnwrap(payload["is_simulator"] as? Bool, "Expected is_simulator boolean")
        let runtimeEnv = try XCTUnwrap(payload["runtime_environment"] as? String, "Expected runtime_environment string")
        let jetsamGateEligible = try XCTUnwrap(
            payload["jetsam_gate_eligible"] as? Bool,
            "Expected jetsam_gate_eligible boolean"
        )
        XCTAssertEqual(jetsamGateEligible, !isSim)
        if isSim {
            XCTAssertEqual(runtimeEnv, "ios_simulator")
        } else {
            XCTAssertTrue(runtimeEnv == "ios" || runtimeEnv == "macos")
        }
        XCTAssertEqual((payload["cloud_egress_bytes"] as? NSNumber)?.uint64Value, 0)
        XCTAssertEqual((payload["network_egress_bytes"] as? NSNumber)?.uint64Value, 0)
    }

    func testBuildSystemTelemetryJsonSimulatorAndPhysicalDeviceFlags() throws {
        let simObj = try parseJsonObject(
            ApplePeripheralBridge.buildSystemTelemetryJson(
                platform: "ios",
                isSimulator: true,
                thermalStatus: "nominal",
                lowPowerMode: false,
                physicalMemoryBytes: 103_079_215_104,
                totalRamMb: 98_304,
                processorCount: 16,
                activeProcessorCount: 16,
                batteryPercent: 100,
                batteryState: "full",
                isCharging: true,
                availableStorageMb: 200_000,
                totalStorageMb: 500_000,
                jetsamAvailableRamMb: 60_000,
                latencyUs: 42
            )
        )
        let simPayload = try XCTUnwrap(simObj["payload"] as? [String: Any])
        XCTAssertEqual(simPayload["is_simulator"] as? Bool, true)
        XCTAssertEqual(simPayload["runtime_environment"] as? String, "ios_simulator")
        XCTAssertEqual(simPayload["jetsam_gate_eligible"] as? Bool, false)
        XCTAssertEqual(simPayload["thermal_measured"] as? Bool, false)
        XCTAssertNil(simPayload["jetsam_available_ram_mb"])
        XCTAssertNil(simPayload["available_ram_mb"])
        XCTAssertNotNil(simPayload["jetsam_note"] as? String)
        XCTAssertEqual((simPayload["cloud_egress_bytes"] as? NSNumber)?.uint64Value, 0)

        let devObj = try parseJsonObject(
            ApplePeripheralBridge.buildSystemTelemetryJson(
                platform: "ios",
                isSimulator: false,
                thermalStatus: "nominal",
                lowPowerMode: false,
                physicalMemoryBytes: 8_589_934_592,
                totalRamMb: 8_192,
                processorCount: 6,
                activeProcessorCount: 6,
                batteryPercent: 82,
                batteryState: "unplugged",
                isCharging: false,
                availableStorageMb: 64_000,
                totalStorageMb: 256_000,
                jetsamAvailableRamMb: 3_280,
                latencyUs: 37
            )
        )
        let devPayload = try XCTUnwrap(devObj["payload"] as? [String: Any])
        XCTAssertEqual(devPayload["is_simulator"] as? Bool, false)
        XCTAssertEqual(devPayload["runtime_environment"] as? String, "ios")
        XCTAssertEqual(devPayload["jetsam_gate_eligible"] as? Bool, true)
        XCTAssertEqual(devPayload["thermal_measured"] as? Bool, true)
        XCTAssertEqual((devPayload["jetsam_available_ram_mb"] as? NSNumber)?.uint64Value, 3_280)
        XCTAssertEqual((devPayload["available_ram_mb"] as? NSNumber)?.uint64Value, 3_280)
        XCTAssertNil(devPayload["jetsam_note"])

        let unmeasuredThermalObj = try parseJsonObject(
            ApplePeripheralBridge.buildSystemTelemetryJson(
                platform: "ios",
                isSimulator: false,
                thermalStatus: "unmeasured",
                lowPowerMode: false,
                physicalMemoryBytes: 8_589_934_592,
                totalRamMb: 8_192,
                processorCount: 6,
                activeProcessorCount: 6,
                batteryPercent: 82,
                batteryState: "unplugged",
                isCharging: false,
                availableStorageMb: 64_000,
                totalStorageMb: 256_000,
                jetsamAvailableRamMb: 3_280,
                latencyUs: 37
            )
        )
        let unmeasuredPayload = try XCTUnwrap(unmeasuredThermalObj["payload"] as? [String: Any])
        XCTAssertEqual(unmeasuredPayload["thermal_measured"] as? Bool, false)
    }

    // MARK: - 14. Camera & GNSS Sample Freshness (`0 <= age <= 30s`)

    func testCameraAndGnssSampleFreshnessEnforceZeroToThirtySecondWindow() throws {
        let now = Date(timeIntervalSince1970: 1_765_900_000.0)
        XCTAssertEqual(ApplePeripheralBridge.maxSensorSampleAgeSeconds, 30.0, accuracy: 0.0001)

        // 1. Fresh camera capture timestamps (0s, 5s, 30s) succeed; stale (31s) and future (-3s) fail closed.
        XCTAssertEqual(
            try ApplePeripheralBridge.validateCameraCaptureTimestamp(
                captureTimestamp: now,
                now: now
            ),
            0.0,
            accuracy: 0.0001
        )
        XCTAssertEqual(
            try ApplePeripheralBridge.validateCameraCaptureTimestamp(
                captureTimestamp: now.addingTimeInterval(-5.0),
                now: now
            ),
            5.0,
            accuracy: 0.0001
        )
        XCTAssertEqual(
            try ApplePeripheralBridge.validateCameraCaptureTimestamp(
                captureTimestamp: now.addingTimeInterval(-30.0),
                now: now
            ),
            30.0,
            accuracy: 0.0001
        )
        XCTAssertThrowsError(
            try ApplePeripheralBridge.validateCameraCaptureTimestamp(
                captureTimestamp: now.addingTimeInterval(-31.0),
                now: now
            )
        )
        XCTAssertThrowsError(
            try ApplePeripheralBridge.validateCameraCaptureTimestamp(
                captureTimestamp: now.addingTimeInterval(3.0),
                now: now
            )
        )

        // Host-clock camera sample age validation (`CMSampleBuffer` / `AVCapturePhoto` path)
        XCTAssertEqual(
            try ApplePeripheralBridge.validateCameraSampleHostClockAge(
                sampleHostTimeSeconds: 1_000.0,
                nowHostTimeSeconds: 1_012.5
            ),
            12.5,
            accuracy: 0.0001
        )
        XCTAssertThrowsError(
            try ApplePeripheralBridge.validateCameraSampleHostClockAge(
                sampleHostTimeSeconds: 1_000.0,
                nowHostTimeSeconds: 1_030.5
            )
        )
        XCTAssertThrowsError(
            try ApplePeripheralBridge.validateCameraSampleHostClockAge(
                sampleHostTimeSeconds: 1_005.0,
                nowHostTimeSeconds: 1_000.0
            )
        )

        let freshCamObj = try parseJsonObject(
            ApplePeripheralBridge.buildVerifiedCameraCaptureResultJson(
                captureTimestamp: now.addingTimeInterval(-4.0),
                width: 1920,
                height: 1080,
                now: now,
                latencyUs: 15
            )
        )
        XCTAssertEqual(freshCamObj["ok"] as? Bool, true)
        let freshCamPayload = try XCTUnwrap(freshCamObj["payload"] as? [String: Any])
        XCTAssertEqual(freshCamPayload["freshness_verified"] as? Bool, true)
        XCTAssertEqual((freshCamPayload["sample_age_seconds"] as? NSNumber)?.doubleValue ?? -1, 4.0, accuracy: 0.001)

        let staleCamObj = try parseJsonObject(
            ApplePeripheralBridge.buildVerifiedCameraCaptureResultJson(
                captureTimestamp: now.addingTimeInterval(-45.0),
                width: 1920,
                height: 1080,
                now: now
            )
        )
        XCTAssertEqual(staleCamObj["ok"] as? Bool, false)
        XCTAssertNotNil(staleCamObj["error"] as? String)

        // 2. Fresh GNSS CLLocation fixes (0s, 5s, 30s) succeed; stale cached fixes (31s, 600s), future (-3s), and negative horizontalAccuracy fail closed.
        let freshCoord = CLLocationCoordinate2D(latitude: 37.7749, longitude: -122.4194)
        let freshLoc = CLLocation(
            coordinate: freshCoord,
            altitude: 18.0,
            horizontalAccuracy: 5.0,
            verticalAccuracy: 8.0,
            timestamp: now.addingTimeInterval(-5.0)
        )
        XCTAssertEqual(
            try ApplePeripheralBridge.validateGnssLocationFreshness(freshLoc, now: now),
            5.0,
            accuracy: 0.0001
        )

        let boundaryLoc = CLLocation(
            coordinate: freshCoord,
            altitude: 18.0,
            horizontalAccuracy: 5.0,
            verticalAccuracy: 8.0,
            timestamp: now.addingTimeInterval(-30.0)
        )
        XCTAssertEqual(
            try ApplePeripheralBridge.validateGnssLocationFreshness(boundaryLoc, now: now),
            30.0,
            accuracy: 0.0001
        )

        for staleAge in [31.0, 600.0] {
            let staleLoc = CLLocation(
                coordinate: freshCoord,
                altitude: 18.0,
                horizontalAccuracy: 5.0,
                verticalAccuracy: 8.0,
                timestamp: now.addingTimeInterval(-staleAge)
            )
            XCTAssertThrowsError(try ApplePeripheralBridge.validateGnssLocationFreshness(staleLoc, now: now))
            let staleGnssObj = try parseJsonObject(
                ApplePeripheralBridge.buildVerifiedGnssFixResultJson(from: staleLoc, now: now)
            )
            XCTAssertEqual(staleGnssObj["ok"] as? Bool, false)
            XCTAssertTrue((staleGnssObj["error"] as? String)?.contains("stale") == true)
        }

        let futureLoc = CLLocation(
            coordinate: freshCoord,
            altitude: 18.0,
            horizontalAccuracy: 5.0,
            verticalAccuracy: 8.0,
            timestamp: now.addingTimeInterval(3.0)
        )
        XCTAssertThrowsError(try ApplePeripheralBridge.validateGnssLocationFreshness(futureLoc, now: now))

        let invalidAccLoc = CLLocation(
            coordinate: freshCoord,
            altitude: 18.0,
            horizontalAccuracy: -1.0,
            verticalAccuracy: 8.0,
            timestamp: now
        )
        XCTAssertThrowsError(try ApplePeripheralBridge.validateGnssLocationFreshness(invalidAccLoc, now: now))

        let validGnssObj = try parseJsonObject(
            ApplePeripheralBridge.buildVerifiedGnssFixResultJson(from: freshLoc, now: now, latencyUs: 22)
        )
        XCTAssertEqual(validGnssObj["ok"] as? Bool, true)
        let validGnssPayload = try XCTUnwrap(validGnssObj["payload"] as? [String: Any])
        XCTAssertEqual(validGnssPayload["freshness_verified"] as? Bool, true)
        XCTAssertEqual((validGnssPayload["fix_age_seconds"] as? NSNumber)?.doubleValue ?? -1, 5.0, accuracy: 0.001)
    }

    @MainActor
    func testPeripheralAuditSummaryNeverClaimsAirGapVerifiedWithoutMeasuredOsSocketWitness() throws {
        let (client, _) = try makeLiveClient()
        let sandboxLedger = try client.privacyLedger()

        let nativeSandboxSummary = SubstrateAppCoordinator.formatPeripheralAuditSummary(
            interfacesCount: 12,
            activeGrantsCount: 0,
            ledger: sandboxLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true
        )
        XCTAssertEqual(nativeSandboxSummary, "12 interfaces probed · 0 active grants · core gate 0 B · OS socket unmeasured")
        XCTAssertFalse(nativeSandboxSummary.contains("air-gap verified"))

        let unbackedSandboxSummary = SubstrateAppCoordinator.formatPeripheralAuditSummary(
            interfacesCount: 12,
            activeGrantsCount: 0,
            ledger: sandboxLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: false
        )
        XCTAssertEqual(unbackedSandboxSummary, "12 interfaces probed · 0 active grants · air-gap unmeasured (iOS sandbox)")
        XCTAssertFalse(unbackedSandboxSummary.contains("air-gap verified"))

        let spoofedInv = ApplePeripheralBridge.probeInventoryJson()
            .replacingOccurrences(of: "\"airgap_verified\":false", with: "\"airgap_verified\":true")
        let spoofSyncObj = try parseJsonObject(try client.updatePeripheralInventory(json: spoofedInv))
        XCTAssertEqual(spoofSyncObj["airgap_verified"] as? Bool, false)

        let coordinator = SubstrateAppCoordinator(client: client)
        coordinator.refreshPeripheralAudit()
        let summary = try XCTUnwrap(coordinator.peripheralAuditSummary)
        XCTAssertFalse(
            summary.contains("air-gap verified"),
            "iOS sandbox coordinator must never print 'air-gap verified': \(summary)"
        )
        XCTAssertTrue(
            summary.contains("OS socket unmeasured"),
            "Expected honest unmeasured OS socket summary, got: \(summary)"
        )

        let measuredZeroJson = """
        {
          "privacy_mode": "sovereign_device_only",
          "cloud_bytes_sent": 0,
          "lan_bytes_sent": 0,
          "local_tokens_processed": 0,
          "air_gap_locked": true,
          "kv_precision": "RotatedQ4_0",
          "active_models": [],
          "cloud_bytes_measured": true,
          "lan_bytes_measured": true,
          "os_socket_posture": "measured_zero",
          "tx_accounting_basis": "measured",
          "ledger_degraded": false,
          "security_status": "measured"
        }
        """
        let measuredLedger = try JSONDecoder().decode(PrivacyLedger.self, from: Data(measuredZeroJson.utf8))
        let verifiedSummary = SubstrateAppCoordinator.formatPeripheralAuditSummary(
            interfacesCount: 12,
            activeGrantsCount: 1,
            ledger: measuredLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true
        )
        XCTAssertEqual(verifiedSummary, "12 interfaces probed · 1 active grants · air-gap verified")

        let sentinelDisqualified = SubstrateAppCoordinator.formatPeripheralAuditSummary(
            interfacesCount: 12,
            activeGrantsCount: 1,
            ledger: measuredLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true,
            uidTxBytes: -1
        )
        XCTAssertFalse(sentinelDisqualified.contains("air-gap verified"))
    }
}
