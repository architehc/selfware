package design.selfware.substrate

import design.selfware.substrate.bridge.SelfwareJsonParser
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ModelBenchmarkParsingTest {

    @Test
    fun parseEnergyThermalSnapshotFiltersNegativeBatteryCoercesZeroEgressAndParsesSimulatorFields() {
        val snap = SelfwareJsonParser.parseEnergyThermalSnapshot(
            JSONObject(
                """
                {
                  "battery_percent": -1,
                  "is_charging": true,
                  "battery_temp_c": 31.25,
                  "thermal_status": "nominal",
                  "thermal_measured": true,
                  "current_now_ua": -425000,
                  "current_avg_ua": -410000,
                  "charge_counter_uah": 2950000,
                  "energy_counter_nwh": 11200000,
                  "voltage_mv": 3920,
                  "charging_source": "none",
                  "energy_measurement_note": "untethered discharge",
                  "available_ram_mb": 4096,
                  "jetsam_available_ram_mb": 3280,
                  "is_simulator": true,
                  "cloud_egress_bytes": 987654
                }
                """.trimIndent()
            )
        )

        assertNull(snap.batteryPercent)
        assertEquals(true, snap.isCharging)
        assertEquals(31.25, snap.batteryTempC!!, 1e-6)
        assertEquals("nominal", snap.thermalStatus)
        assertEquals(true, snap.thermalMeasured)
        assertEquals(-425000L, snap.currentNowUa)
        assertEquals(-410000L, snap.currentAvgUa)
        assertEquals(2950000L, snap.chargeCounterUah)
        assertEquals(11200000L, snap.energyCounterNwh)
        assertEquals(3920, snap.voltageMv)
        assertEquals(4096L, snap.availableRamMb)
        assertEquals(3280L, snap.jetsamAvailableRamMb)
        assertEquals(true, snap.isSimulator)
        assertEquals(0L, snap.cloudEgressBytes)
    }

    @Test
    fun parseEnergyThermalSnapshotReturnsNullInsteadOfZeroOnInvalidNumericAndBooleanTypes() {
        val badSnap = SelfwareJsonParser.parseEnergyThermalSnapshot(
            JSONObject(
                """
                {
                  "battery_percent": "bad",
                  "is_charging": "not_a_bool",
                  "battery_temp_c": "nan",
                  "thermal_measured": "not_a_bool",
                  "current_now_ua": true,
                  "current_avg_ua": {},
                  "charge_counter_uah": "bad_long",
                  "energy_counter_nwh": [],
                  "voltage_mv": false,
                  "available_ram_mb": "unknown",
                  "jetsam_available_ram_mb": {},
                  "is_simulator": 123,
                  "cloud_egress_bytes": 42
                }
                """.trimIndent()
            )
        )

        assertNull(badSnap.batteryPercent)
        assertNull(badSnap.isCharging)
        assertNull(badSnap.batteryTempC)
        assertNull(badSnap.thermalMeasured)
        assertNull(badSnap.currentNowUa)
        assertNull(badSnap.currentAvgUa)
        assertNull(badSnap.chargeCounterUah)
        assertNull(badSnap.energyCounterNwh)
        assertNull(badSnap.voltageMv)
        assertNull(badSnap.availableRamMb)
        assertNull(badSnap.jetsamAvailableRamMb)
        assertNull(badSnap.isSimulator)
        assertEquals(0L, badSnap.cloudEgressBytes)
    }

    @Test
    fun parseModelBenchmarkRecordHandlesMeasuredNonMeasuredZeroEgressAndInvalidNumericStrings() {
        val measured = SelfwareJsonParser.parseModelBenchmarkRecord(
            """
            {
              "ok": true,
              "record": {
                "model_id": "functiongemma-270m-it",
                "size_bytes": 286155776,
                "device_model": "Seeker",
                "platform": "android",
                "status": "measured",
                "prefill_tps": 10.99,
                "decode_tps": 3.25,
                "peak_rss_mb": 941,
                "cloud_egress_bytes": 5555,
                "required_ram_mb": 420,
                "available_ram_mb": 2717,
                "compute_backend": "vulkan-gpu",
                "kv_precision": "RotatedQ4_0"
              }
            }
            """.trimIndent()
        )
        assertEquals("functiongemma-270m-it", measured.modelId)
        assertEquals(286155776L, measured.sizeBytes)
        assertEquals("measured", measured.status)
        assertEquals(10.99, measured.prefillTps!!, 1e-6)
        assertEquals(3.25, measured.decodeTps!!, 1e-6)
        assertEquals(941L, measured.peakRssMb)
        assertEquals(0L, measured.cloudEgressBytes)
        assertEquals(420L, measured.requiredRamMb)
        assertEquals(2717L, measured.availableRamMb)

        val refused = SelfwareJsonParser.parseModelBenchmarkRecord(
            """
            {
              "model_id": "ternary-bonsai-2.5-27b-ptq1",
              "size_bytes": 5990000000,
              "device_model": "Seeker",
              "platform": "android",
              "status": "oom_preflight_refused",
              "prefill_tps": 88.8,
              "decode_tps": 44.4,
              "peak_rss_mb": "bad_peak",
              "required_ram_mb": "bad_req",
              "available_ram_mb": true,
              "cloud_egress_bytes": 999,
              "refusal_reason": "insufficient RAM"
            }
            """.trimIndent()
        )
        assertEquals("oom_preflight_refused", refused.status)
        assertNull(refused.prefillTps)
        assertNull(refused.decodeTps)
        assertNull(refused.peakRssMb)
        assertNull(refused.requiredRamMb)
        assertNull(refused.availableRamMb)
        assertEquals(0L, refused.cloudEgressBytes)
        assertEquals("insufficient RAM", refused.refusalReason)
    }
}
