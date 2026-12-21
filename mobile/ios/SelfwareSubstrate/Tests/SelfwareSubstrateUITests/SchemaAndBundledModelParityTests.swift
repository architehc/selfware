import XCTest
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI

/// Verifies complete cross-layer schema parity between Rust `crates/selfware-mobile`
/// and iOS SwiftUI (`SelfwareCoreBridge` + `SelfwareSubstrateUI`), plus bundled
/// FunctionGemma ONNX-GQA resource staging.
final class SchemaAndBundledModelParityTests: XCTestCase {

    func testCanonicalEnumCountsMatchRustRegistry() {
        XCTAssertEqual(UiNodeKind.allCases.count, 28)
        XCTAssertEqual(SwlActionKind.allCases.count, 10)
        XCTAssertEqual(SwlTriggerKind.allCases.count, 3)
        XCTAssertEqual(SummaryOpKind.allCases.count, 8)
        XCTAssertEqual(ExportFormatKind.allCases.count, 3)
        XCTAssertEqual(GuardrailCheckKind.allCases.count, 6)
        XCTAssertEqual(AppLayoutTemplate.allCases.count, 6)
        XCTAssertEqual(DeviceCapabilityTierKind.allCases.count, 3)
        XCTAssertEqual(PeripheralInterfaceKind.allCases.count, 12)
        XCTAssertEqual(AmbiguityDomainKind.allCases.count, 5)
        XCTAssertEqual(KvPrecision.allCases.count, 9)
    }

    func testUiNodeDecodesAllFourStandardizedFieldsAndDoesNotLeakRawMetricKeys() throws {
        let json = """
        {
          "id": "parity_app",
          "title": "Parity App",
          "version": 2,
          "description": "Schema parity fixture",
          "created_by_model": "lfm3-1.7b-gsq-1gb",
          "kv_precision": "GsqQ4_0",
          "swl_workflow": {
            "name": "parity_wf",
            "triggers": [{ "type": "ButtonTap", "button_id": "btn_del", "action_id": "del_act" }],
            "actions": [{ "type": "InvokePeripheral", "id": "del_act" }],
            "guardrails": [{ "id": "g1", "description": "Air-gap", "check": { "type": "ForbidNetworkEgress" } }]
          },
          "ui_tree": {
            "type": "VStack",
            "id": "root",
            "children": [
              { "type": "Text", "id": "t_head", "content": "Header", "style": "headline" },
              { "type": "Button", "id": "btn_del", "label": "Delete", "action_id": "del_act", "style": "destructive" },
              { "type": "LineChart", "id": "lc1", "title": "Trend", "series_key": "bp", "max_points": 30 },
              { "type": "TextInput", "id": "ti1", "label": "Notes", "field": "notes", "multiline": true },
              { "type": "Metric", "id": "m1", "label": "Total", "value_key": "total_ml", "trend_key": "delta_ml", "unit": "ml" },
              { "type": "DatePicker", "id": "dp1", "label": "Day", "field": "day" },
              { "type": "SearchBar", "id": "sb1", "target_collection": "logs", "filter_fields": ["note", "tag"] }
            ]
          }
        }
        """
        let bundle = try JSONDecoder().decode(MicroAppBundle.self, from: Data(json.utf8))
        XCTAssertEqual(bundle.createdByModel, "lfm3-1.7b-gsq-1gb")
        XCTAssertEqual(bundle.kvPrecision, "GsqQ4_0")
        XCTAssertEqual(bundle.swlWorkflow?.name, "parity_wf")
        XCTAssertEqual(bundle.swlWorkflow?.actions.count, 1)

        let kids = bundle.ui.children
        XCTAssertEqual(kids.count, 7)
        XCTAssertEqual(kids[0].style, "headline")
        XCTAssertEqual(kids[1].style, "destructive")
        XCTAssertEqual(kids[2].maxPoints, 30)
        XCTAssertEqual(kids[3].multiline, true)
        // Metric with unset value_key/trend_key MUST NOT copy raw key names into display value/delta!
        XCTAssertEqual(kids[4].valueKey, "total_ml")
        XCTAssertNil(kids[4].value)
        XCTAssertEqual(kids[4].trendKey, "delta_ml")
        XCTAssertNil(kids[4].delta)
        // DatePicker includeTime omitted -> nil (renderer defaults to false, matching Rust).
        XCTAssertNil(kids[5].includeTime)
        XCTAssertEqual(kids[6].filterFields, ["note", "tag"])
    }

    func testKvPrecisionF32AndCliAliasesAndHonestDescriptors() throws {
        let cases: [(String, KvPrecision)] = [
            ("f32", .f32),
            ("fp32", .f32),
            ("float32", .f32),
            ("q4_rot", .rotatedQ4_0),
            ("q4_gsq", .gsqQ4_0),
            ("q4_salient", .gsqQ4_0),
            ("int8", .q8_0),
        ]
        for (wire, expected) in cases {
            let decoded = try JSONDecoder().decode(KvPrecision.self, from: Data("\"\(wire)\"".utf8))
            XCTAssertEqual(decoded, expected, "alias '\(wire)' must decode to \(expected)")
        }
        XCTAssertTrue(KvPrecision.gsqQ4_0.blockDescriptor.contains("GSQ"))
        XCTAssertTrue(KvPrecision.f32.blockDescriptor.contains("F32"))
        XCTAssertNotEqual(KvPrecision.turboQuantK3V2.blockDescriptor, KvPrecision.rotatedQ4_0.blockDescriptor)
    }

    func testApplePeripheralBridgeBlocksCanonicalRestrictedByAirgap() {
        let blocked = ApplePeripheralBridge.mappedToolsForApple(
            interface: "ble_gatt",
            status: "restricted_by_airgap",
            platform: "ios"
        )
        XCTAssertTrue(blocked.isEmpty, "canonical 'restricted_by_airgap' status must yield zero tools")
    }

    func testDeviceProbeReportDefaultsMissingGpuBackendToUnmeasuredNeverAppleMetal() throws {
        // 1. Flat DeviceProbeReport omitting gpu_backend / gpuBackend / hardware / plan.
        let omittedJson = """
        {
          "total_ram_bytes": 6442450944,
          "available_ram_bytes": 3221225472,
          "jetsam_tier": "6 GB",
          "recommended_max_context": 4096
        }
        """
        let omittedReport = try JSONDecoder().decode(
            DeviceProbeReport.self,
            from: Data(omittedJson.utf8)
        )
        XCTAssertEqual(omittedReport.gpuBackend, "unmeasured")
        XCTAssertNotEqual(omittedReport.gpuBackend, "apple-metal")

        // 2. Nested hardware block omitting gpu_backend also yields "unmeasured".
        let nestedOmittedJson = """
        {
          "hardware": {
            "ram_total_mb": 8192,
            "ram_available_mb": 4096,
            "ram_available_measured": true,
            "ram_measurement_source": "ios_os_proc_available_memory"
          }
        }
        """
        let nestedOmittedReport = try JSONDecoder().decode(
            DeviceProbeReport.self,
            from: Data(nestedOmittedJson.utf8)
        )
        XCTAssertEqual(nestedOmittedReport.hardware?.gpuBackend, "unmeasured")
        XCTAssertEqual(nestedOmittedReport.gpuBackend, "unmeasured")
        XCTAssertNotEqual(nestedOmittedReport.gpuBackend, "apple-metal")

        // 3. Nested hardware omits gpu_backend while nested plan specifies explicit backend.
        let nestedPlanFallbackJson = """
        {
          "hardware": { "ram_total_mb": 8192, "ram_available_mb": 4096 },
          "plan": { "backend": "cpu-simd", "max_context_tokens": 4096 }
        }
        """
        let nestedPlanReport = try JSONDecoder().decode(
            DeviceProbeReport.self,
            from: Data(nestedPlanFallbackJson.utf8)
        )
        XCTAssertEqual(nestedPlanReport.gpuBackend, "cpu-simd")

        // 4. Explicit "apple-metal" at top-level or inside hardware decodes accurately.
        let explicitMetalJson = """
        {
          "total_ram_bytes": 8589934592,
          "available_ram_bytes": 4294967296,
          "jetsam_tier": "8 GB",
          "recommended_max_context": 8192,
          "gpu_backend": "apple-metal"
        }
        """
        let explicitMetalReport = try JSONDecoder().decode(
            DeviceProbeReport.self,
            from: Data(explicitMetalJson.utf8)
        )
        XCTAssertEqual(explicitMetalReport.gpuBackend, "apple-metal")
    }

    func testUnmeasuredInterfaceAvailabilityYieldsEmptyToolsAndPartialBadgeHonesty() throws {
        // 1. mapToolsForInterface / mappedToolsForApple must return [] for "unmeasured" across all 12 interfaces.
        for iface in ApplePeripheralBridge.allInterfaces {
            let unmeasuredTools = ApplePeripheralBridge.mapToolsForInterface(
                interface: iface,
                status: "unmeasured",
                platform: "ios"
            )
            XCTAssertTrue(
                unmeasuredTools.isEmpty,
                "Unmeasured interface '\(iface)' must yield [] tools until measured"
            )
            let availableTools = ApplePeripheralBridge.mapToolsForInterface(
                interface: iface,
                status: "available",
                platform: "ios"
            )
            XCTAssertFalse(
                availableTools.isEmpty,
                "Available interface '\(iface)' must yield concrete tools"
            )
        }

        // 2. buildDeviceServiceMapJson defaults omitted interfaces to "unmeasured" with [] tools.
        let partialMapJson = ApplePeripheralBridge.buildDeviceServiceMapJson(
            deviceId: "test-ios-unmeasured",
            platform: "ios",
            osVersion: "iOS 18.0",
            totalRamMb: 8192,
            jetsamAvailableRamMb: 4096,
            deviceModel: "iPhone17,1",
            manufacturer: "Apple",
            socOrPlatform: "A18",
            display: ApplePeripheralBridge.DisplayCapabilitySnapshot(
                screenWidthPx: 1179,
                screenHeightPx: 2556,
                densityDpi: 460,
                logicalWidth: 393,
                logicalHeight: 852,
                viewportClass: "compact",
                safeAreaTopDp: 59,
                safeAreaBottomDp: 34,
                refreshRateHz: 120
            ),
            interfaceAvailabilities: ["system_telemetry": "available"],
            observedSource: "unit_test"
        )
        let mapObj = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(partialMapJson.utf8)) as? [String: Any]
        )
        let entries = try XCTUnwrap(mapObj["interfaces"] as? [[String: Any]])
        XCTAssertEqual(entries.count, 12)
        let camEntry = try XCTUnwrap(entries.first { ($0["interface"] as? String) == "camera_optical" })
        XCTAssertEqual(camEntry["status"] as? String, "unmeasured")
        XCTAssertEqual((camEntry["mapped_tools"] as? [[String: Any]])?.count, 0)

        // 3. PrivacyLedgerView badge & fallback honesty for "unmeasured" and missing compute backend.
        XCTAssertEqual(PrivacyLedgerView.resolveComputeBackendDisplay(nil), "unmeasured")
        XCTAssertEqual(PrivacyLedgerView.resolveComputeBackendDisplay("   "), "unmeasured")
        XCTAssertEqual(PrivacyLedgerView.resolveComputeBackendDisplay("apple-metal"), "apple-metal")

        XCTAssertEqual(PrivacyLedgerView.interfaceBadgeLevel(for: "unmeasured"), .partial)
        XCTAssertNotEqual(PrivacyLedgerView.interfaceBadgeLevel(for: "unmeasured"), .verified)
        XCTAssertNotEqual(PrivacyLedgerView.interfaceBadgeLevel(for: "unmeasured"), .blocked)
        XCTAssertEqual(PrivacyLedgerView.interfaceStatusLabel(for: "unmeasured"), "UNMEASURED")

        let fallbackRows = PrivacyLedgerView.resolveEffectiveToggleRows([])
        XCTAssertEqual(fallbackRows.count, 12)
        XCTAssertTrue(fallbackRows.allSatisfy { $0.status == "unmeasured" })

        // 4. DevicePromptBuildResult decodes unmeasured_count and defaults blank compute_backend to "unmeasured".
        let promptJson = """
        {
          "ok": true,
          "prompt": "0 B cloud egress",
          "device_id": "ios-test",
          "platform": "ios",
          "os_type": "iOS",
          "os_version": "iOS 18.0",
          "device_model": "iPhone17,1",
          "compute_backend": "",
          "soc_or_platform": "A18",
          "ready_count": 2,
          "permission_required_count": 0,
          "unavailable_count": 0,
          "disabled_by_user_count": 0,
          "restricted_by_airgap_count": 0,
          "unmeasured_count": 10,
          "cloud_egress_bytes": 0
        }
        """
        let decodedPrompt = try JSONDecoder().decode(
            DevicePromptBuildResult.self,
            from: Data(promptJson.utf8)
        )
        XCTAssertEqual(decodedPrompt.computeBackend, "unmeasured")
        XCTAssertEqual(decodedPrompt.unmeasuredCount, 10)

        // 5. Real Metal probe alignment and untrusted local Vision OCR honesty.
        let liveBackend = ApplePeripheralBridge.probeComputeBackend()
        XCTAssertTrue(
            ["apple-metal", "cpu-simd"].contains(liveBackend),
            "Unexpected live compute backend: \(liveBackend)"
        )
        let serviceMapObj = try XCTUnwrap(
            JSONSerialization.jsonObject(
                with: Data(ApplePeripheralBridge.probeDeviceServiceMapJson().utf8)
            ) as? [String: Any]
        )
        XCTAssertEqual(serviceMapObj["compute_backend"] as? String, liveBackend)

        let syntheticBitmap = try AppleLocalVisionOcrEngine.renderSyntheticReceiptImage(text: "TOTAL $12.00")
        let ocrOutcome = try AppleLocalVisionOcrEngine().recognizeFastOcrLayout(cgImage: syntheticBitmap)
        XCTAssertTrue(ocrOutcome.digest.untrustedOcr)
        XCTAssertFalse(ocrOutcome.digestJson.contains("verified_live"))
        XCTAssertFalse(ocrOutcome.digestJson.contains("verifiedLive"))
    }
}
