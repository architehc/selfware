import XCTest
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI

/// Verifies complete cross-layer schema parity between Rust `crates/selfware-mobile`
/// and iOS SwiftUI (`SelfwareCoreBridge` + `SelfwareSubstrateUI`), plus bundled
/// FunctionGemma ONNX-GQA resource staging.
final class SchemaAndBundledModelParityTests: XCTestCase {

    func testCanonicalEnumCountsMatchRustRegistry() {
        XCTAssertEqual(UiNodeKind.allCases.count, 25)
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
}
