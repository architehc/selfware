package design.selfware.substrate

import design.selfware.substrate.bridge.AmbiguityDomainKind
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.DeviceCapabilityTierKind
import design.selfware.substrate.bridge.ExportFormatKind
import design.selfware.substrate.bridge.GuardrailCheckKind
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.PeripheralInterfaceKind
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SummaryOpKind
import design.selfware.substrate.bridge.SwlActionKind
import design.selfware.substrate.bridge.SwlTriggerKind
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class SchemaAndBundledModelParityTest {

    @Test
    fun canonicalEnumCountsMatchRustRegistry() {
        assertEquals(28, UiNodeKind.entries.size)
        assertEquals(10, SwlActionKind.entries.size)
        assertEquals(3, SwlTriggerKind.entries.size)
        assertEquals(8, SummaryOpKind.entries.size)
        assertEquals(3, ExportFormatKind.entries.size)
        assertEquals(6, GuardrailCheckKind.entries.size)
        assertEquals(6, AppLayoutTemplate.entries.size)
        assertEquals(3, DeviceCapabilityTierKind.entries.size)
        assertEquals(12, PeripheralInterfaceKind.entries.size)
        assertEquals(5, AmbiguityDomainKind.entries.size)
        assertEquals(10, KvPrecision.entries.size)
        assertEquals("deterministic_fallback", InferenceMode.OFFLINE_DETERMINISTIC.wireValue)
    }

    @Test
    fun uiNodeDecodesAllFourStandardizedFieldsAndDoesNotLeakRawMetricKeys() {
        val raw = """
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
        """.trimIndent()

        val bundle = SelfwareJsonParser.parseMicroAppBundle(raw)
        assertEquals("lfm3-1.7b-gsq-1gb", bundle.createdByModel)
        assertEquals("GsqQ4_0", bundle.kvPrecision)
        assertEquals("parity_wf", bundle.swlWorkflow?.name)
        assertEquals(listOf("InvokePeripheral"), bundle.swlWorkflow?.actionTypes)
        assertEquals(listOf("ButtonTap"), bundle.swlWorkflow?.triggerTypes)
        assertEquals(listOf("ForbidNetworkEgress"), bundle.swlWorkflow?.guardrailTypes)

        val kids = bundle.ui.children
        assertEquals(7, kids.size)
        assertEquals("headline", kids[0].style)
        assertEquals("destructive", kids[1].style)
        assertEquals(30, kids[2].maxPoints)
        assertEquals(true, kids[3].multiline)
        // Metric with unset value_key/trend_key must NOT leak raw key strings into display fields.
        assertEquals("total_ml", kids[4].valueKey)
        assertNull(kids[4].value)
        assertEquals("delta_ml", kids[4].trendKey)
        assertNull(kids[4].delta)
        assertNull(kids[5].includeTime)
        assertEquals(listOf("note", "tag"), kids[6].filterFields)
    }

    @Test
    fun kvPrecisionSupportsF32AndAllRustAliasesAndHonestDescriptors() {
        assertEquals(KvPrecision.F32, KvPrecision.fromJsonAny("f32"))
        assertEquals(KvPrecision.F32, KvPrecision.fromJsonAny("fp32"))
        assertEquals(KvPrecision.F32, KvPrecision.fromJsonAny("float32"))
        assertEquals(KvPrecision.F32, KvPrecision.fromJsonAny(8))
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAny("q4_rot"))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAny("q4_gsq"))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAny("q4_salient"))
        assertEquals(KvPrecision.Q8_0, KvPrecision.fromJsonAny("int8"))
        assertTrue(KvPrecision.GSQ_Q4_0.blockDescriptor.contains("GSQ"))
        assertTrue(KvPrecision.F32.blockDescriptor.contains("F32"))
        assertNotEquals(KvPrecision.TURBOQUANT_K3V2.blockDescriptor, KvPrecision.ROTATED_Q4_0.blockDescriptor)
    }

    @Test
    fun parseCapabilityPromptBudgetRejectsOkFalseInsteadOfFabricatingDefaults() {
        val errJson = """{"ok":false,"error":"invalid device_service_map_json"}"""
        assertThrows(IllegalArgumentException::class.java) {
            SelfwareJsonParser.parseCapabilityPromptBudget(errJson)
        }
    }

    @Test
    fun androidPeripheralBridgeBlocksCanonicalRestrictedByAirgap() {
        val blockedCanonical = AndroidPeripheralBridge.mapToolsForAndroidInterface("ble_gatt", "restricted_by_airgap")
        assertTrue("canonical restricted_by_airgap must yield zero tools", blockedCanonical.isEmpty())
        val blockedLegacy = AndroidPeripheralBridge.mapToolsForAndroidInterface("ble_gatt", "restricted_by_air_gap")
        assertTrue("legacy restricted_by_air_gap must yield zero tools", blockedLegacy.isEmpty())
        val allowed = AndroidPeripheralBridge.mapToolsForAndroidInterface("ble_gatt", "available")
        assertTrue("available ble_gatt must expose tools", allowed.isNotEmpty())
    }
}
