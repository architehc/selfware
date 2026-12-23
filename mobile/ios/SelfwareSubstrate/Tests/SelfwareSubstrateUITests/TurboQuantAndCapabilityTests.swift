import XCTest
@testable import SelfwareCoreBridge

/// Deep iOS/macOS C-ABI & Swift verification for:
/// 1. Real OS-measured RAM & GPU capability probing (`DeviceProbeReport.hardware`),
/// 2. TurboQuant+QJL (`TurboQuantK3V2`) + GSQ/FWHT KV precision switching and wire parsing,
/// 3. Capability-tiered Router / Builder / Clinical prompt generation (`buildCapabilityPrompt`)
///    including iOS hardware restrictions (CoreNFC modal sheet, USB MFi, 0 B cloud egress).
final class TurboQuantAndCapabilityTests: XCTestCase {

    private func makeTempClient() throws -> (SelfwareSubstrateClient, URL) {
        let fm = FileManager.default
        let dir = fm.temporaryDirectory
            .appendingPathComponent("selfware-ios-tq-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = dir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = dir.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.tq-tests.\(UUID().uuidString)",
            account: "tq-test-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        return (client, dir)
    }

    func testKvPrecisionCodableRoundTripCoversAllEightVariantsAndAliases() throws {
        let cases: [(String, KvPrecision)] = [
            ("\"auto\"", .auto),
            ("\"GsqQ4_0\"", .gsqQ4_0),
            ("\"gsq_q4_0\"", .gsqQ4_0),
            ("\"gsq\"", .gsqQ4_0),
            ("\"RotatedQ4_0\"", .rotatedQ4_0),
            ("\"rotated_q4_0\"", .rotatedQ4_0),
            ("\"Q8_0\"", .q8_0),
            ("\"F16\"", .f16),
            ("\"F32\"", .f32),
            ("\"RotatedQ4K2V\"", .rotatedQ4K2V),
            ("\"k4v2\"", .rotatedQ4K2V),
            ("\"tq\"", .rotatedQ4K2V),
            ("\"TurboQuantK3V2\"", .turboQuantK3V2),
            ("\"turboquant_k3v2\"", .turboQuantK3V2),
            ("\"turboquant\"", .turboQuantK3V2),
            ("\"tq32\"", .turboQuantK3V2),
            ("\"RotatedQ2_0\"", .rotatedQ2_0),
            ("\"q2_rot\"", .rotatedQ2_0),
        ]
        let decoder = JSONDecoder()
        for (json, expected) in cases {
            let decoded = try decoder.decode(KvPrecision.self, from: Data(json.utf8))
            XCTAssertEqual(decoded, expected, "Failed to decode \(json)")
        }
        XCTAssertTrue(KvPrecision.turboQuantK3V2.label.contains("QJL"))
        XCTAssertTrue(KvPrecision.gsqQ4_0.label.contains("GSQ"))
        XCTAssertEqual(KvPrecision.allCases.count, 9)
    }

    func testLiveDeviceProbeDecodesMeasuredHardwareRamGpuAndPCores() throws {
        let (client, dir) = try makeTempClient()
        defer { try? FileManager.default.removeItem(at: dir) }

        let probe = try client.probeDevice()
        XCTAssertGreaterThan(probe.totalRamBytes, 512 * 1024 * 1024)
        XCTAssertGreaterThan(probe.availableRamBytes, 0, "Nested Rust available RAM must decode non-zero")
        XCTAssertLessThanOrEqual(probe.availableRamBytes, probe.totalRamBytes)
        XCTAssertGreaterThanOrEqual(probe.recommendedMaxContext, 2048)

        let hw = try XCTUnwrap(probe.hardware, "sw_mobile_probe_device_json must include hardware block")
        XCTAssertGreaterThan(hw.ramTotalMb, 512)
        XCTAssertGreaterThan(hw.ramAvailableMb, 0)
        XCTAssertLessThanOrEqual(hw.ramAvailableMb, hw.ramTotalMb)
        XCTAssertGreaterThanOrEqual(hw.perfCpuCores, 1)
        XCTAssertLessThanOrEqual(hw.perfCpuCores, hw.cpuCores)
        XCTAssertGreaterThanOrEqual(hw.pageSizeBytes, 4096)
        XCTAssertFalse(hw.cpuIsa.isEmpty)
        XCTAssertFalse(hw.ramMeasurementSource.isEmpty)
        #if os(macOS)
        XCTAssertTrue(hw.ramAvailableMeasured, "macOS must measure real Mach VM available RAM")
        XCTAssertEqual(hw.ramMeasurementSource, "macos_mach_vm_statistics64")
        XCTAssertEqual(hw.gpuBackend, "apple-metal")
        XCTAssertTrue(hw.gpuUnifiedMemory)
        #endif
    }

    func testSetKvPrecisionRoundTripSwitchesTurboQuantAndPropagatesToProbe() throws {
        let (client, dir) = try makeTempClient()
        defer { try? FileManager.default.removeItem(at: dir) }

        // 1. Switch to TurboQuantK3V2 (3.5-bit QJL K / 2.25-bit V = 5.57x F16 / 11.13x F32).
        let tq = try client.setKvPrecision(.turboQuantK3V2)
        XCTAssertTrue(tq.ok)
        XCTAssertEqual(tq.kvPrecision, .turboQuantK3V2)
        XCTAssertEqual(tq.kvPrecisionCli, "turboquant_k3v2")
        XCTAssertTrue(tq.overrideActive)
        XCTAssertEqual(tq.cloudEgressBytes, 0)
        XCTAssertGreaterThan(tq.compressionVsF16, 5.5)
        XCTAssertGreaterThan(tq.compressionVsF32, 11.0)

        let probeAfterTq = try client.probeDevice()
        XCTAssertEqual(probeAfterTq.recommendedKvPrecision, .turboQuantK3V2)

        // 2. AGENTS.md Rule-2 sign-off (Ivo): [A-2] cool KV (`GsqQ4_0`) fails closed when thermal posture is unmeasured,
        //    and switches cleanly through `GsqQ4_0`, `RotatedQ4K2V`, and `RotatedQ2_0` once measured Nominal thermal arrives.
        XCTAssertThrowsError(try client.setKvPrecision(.gsqQ4_0))
        client.onLifecycleEvent(.thermalChange, thermalLevel: .nominal)

        let gsq = try client.setKvPrecision(.gsqQ4_0)
        XCTAssertEqual(gsq.kvPrecision, .gsqQ4_0)
        XCTAssertEqual(gsq.kvPrecisionCli, "gsq_q4_0")
        XCTAssertGreaterThan(gsq.compressionVsF16, 3.0)

        let q4k2v = try client.setKvPrecision(.rotatedQ4K2V)
        XCTAssertEqual(q4k2v.kvPrecision, .rotatedQ4K2V)
        XCTAssertGreaterThan(q4k2v.compressionVsF16, 4.7)

        let q2 = try client.setKvPrecision(.rotatedQ2_0)
        XCTAssertEqual(q2.kvPrecision, .rotatedQ2_0)
        XCTAssertGreaterThan(q2.compressionVsF16, 7.0)

        // 3. Reset back to Auto.
        let autoResp = try client.setKvPrecision(.auto)
        XCTAssertTrue(autoResp.ok)
        XCTAssertFalse(autoResp.overrideActive)

        // 4. Reject invalid precision names cleanly.
        XCTAssertThrowsError(try client.setKvPrecisionJson("bogus_int3"))
    }

    func testBuildCapabilityPromptEnforcesIosHardwareRulesAndZeroCloudEgress() throws {
        let (client, dir) = try makeTempClient()
        defer { try? FileManager.default.removeItem(at: dir) }

        let iosServiceMap = """
        {
          "device_id": "iphone-17-pro-test",
          "device_model": "iPhone18,1",
          "platform": "ios",
          "os_version": "26.6.1",
          "total_ram_mb": 11721,
          "screen_width_px": 1206,
          "screen_height_px": 2622,
          "density_dpi": 460,
          "interfaces": [
            {"interface": "audio_mic", "status": "permission_required", "observed_source": "AVAudioSession", "mapped_tools": []},
            {"interface": "nfc_ndef", "status": "available", "observed_source": "CoreNFC", "platform_restriction": "CoreNFC foreground modal scan sheet only", "mapped_tools": []},
            {"interface": "usb_host", "status": "hardware_absent", "observed_source": "iOS", "platform_restriction": "No generic USB-OTG on iOS", "mapped_tools": []}
          ],
          "seeker_specific": []
        }
        """

        let budget = try client.buildCapabilityPrompt(
            deviceServiceMapJson: iosServiceMap,
            appId: "ios_hydration_log"
        )
        XCTAssertEqual(budget.cloudEgressBytes, 0)
        XCTAssertGreaterThan(budget.maxContextTokens, 0)
        XCTAssertGreaterThan(budget.maxBuilderTokens, 0)
        XCTAssertGreaterThan(budget.maxWidgets, 0)
        XCTAssertGreaterThan(budget.promptTokenEstimateRouter, 10)
        XCTAssertGreaterThan(budget.promptTokenEstimateBuilder, 20)
        XCTAssertTrue(budget.routerSystemPrompt.contains("0 B cloud egress"))
        XCTAssertTrue(budget.routerSystemPrompt.contains("Active app_id=ios_hydration_log."))
        XCTAssertTrue(budget.builderSystemPrompt.contains("CoreNFC"))
        XCTAssertTrue(budget.builderSystemPrompt.contains("0 B cloud egress"))

        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
    }
}
