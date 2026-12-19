package design.selfware.substrate

import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.SelfwareJsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class TurboQuantAndCapabilityUnitTest {

    @Test
    fun kvPrecisionParsesAllEightVariantsAndTurboQuantAndGsqAliases() {
        assertEquals(KvPrecision.AUTO, KvPrecision.fromJsonAny("auto"))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAny("gsq"))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAny("gsq_q4_0"))
        assertEquals(KvPrecision.GSQ_Q4_0, KvPrecision.fromJsonAny(7))
        assertEquals(KvPrecision.ROTATED_Q4_0, KvPrecision.fromJsonAny("rotated_q4_0"))
        assertEquals(KvPrecision.Q8_0, KvPrecision.fromJsonAny("q8_0"))
        assertEquals(KvPrecision.F16, KvPrecision.fromJsonAny("f16"))
        assertEquals(KvPrecision.ROTATED_Q4K2V, KvPrecision.fromJsonAny("q4k2v"))
        assertEquals(KvPrecision.ROTATED_Q4K2V, KvPrecision.fromJsonAny("tq"))
        assertEquals(KvPrecision.TURBOQUANT_K3V2, KvPrecision.fromJsonAny("turboquant"))
        assertEquals(KvPrecision.TURBOQUANT_K3V2, KvPrecision.fromJsonAny("turboquant_k3v2"))
        assertEquals(KvPrecision.TURBOQUANT_K3V2, KvPrecision.fromJsonAny("tq32"))
        assertEquals(KvPrecision.TURBOQUANT_K3V2, KvPrecision.fromJsonAny(5))
        assertEquals(KvPrecision.ROTATED_Q2_0, KvPrecision.fromJsonAny("q2_rot"))
        assertEquals(KvPrecision.ROTATED_Q2_0, KvPrecision.fromJsonAny(6))
    }

    @Test
    fun deviceProbeReportDecodesNestedRustHardwareProfileAndPlan() {
        val raw = """
            {
              "ok": true,
              "hardware": {
                "ram_total_mb": 7494,
                "ram_available_mb": 3420,
                "perf_cpu_cores": 4,
                "cpu_isa": "aarch64-neon-dotprod",
                "gpu_backend": "vulkan",
                "gpu_name": "Mali-G615 MC2",
                "gpu_unified_memory": true,
                "ram_measurement_source": "linux_proc_meminfo"
              },
              "profile": {
                "total_ram_mb": 7494,
                "available_ram_mb": 3420
              },
              "plan": {
                "recommended_tier": "tier1_balanced_8gb",
                "kv_precision": "TurboQuantK3V2",
                "max_context_tokens": 2048,
                "backend": "cpu-simd"
              }
            }
        """.trimIndent()

        val report = SelfwareJsonParser.parseDeviceProbeReport(raw)
        assertEquals(7494L * 1024L * 1024L, report.totalRamBytes)
        assertEquals(3420L * 1024L * 1024L, report.availableRamBytes)
        assertEquals(KvPrecision.TURBOQUANT_K3V2, report.recommendedKvPrecision)
        assertEquals(2048, report.recommendedMaxContext)
        assertEquals("vulkan", report.gpuBackend)
        assertEquals(4, report.perfCpuCores)
        assertEquals("aarch64-neon-dotprod", report.cpuIsa)
        assertEquals("Mali-G615 MC2", report.gpuName)
        assertTrue(report.gpuUnifiedMemory)
        assertEquals("linux_proc_meminfo", report.ramMeasurementSource)
    }

    @Test
    fun capabilityPromptBudgetAndSetKvPrecisionMatchRustFfiSchema() {
        val promptJson = """
            {
              "ok": true,
              "capability_prompt": {
                "tier": "tier0_constrained_4gb",
                "tier_label": "tier0_constrained_4gb",
                "kv_precision": "TurboQuantK3V2",
                "max_context_tokens": 2048,
                "max_router_tokens": 128,
                "max_builder_tokens": 256,
                "max_widgets": 6,
                "allow_chained_workflows": false,
                "allow_medgemma_clinical": false,
                "thermal_throttled": false,
                "low_power_mode": false,
                "compute_backend": "cpu-arm64-neon",
                "router_system_prompt": "Selfware Mobile Router (FunctionGemma-270M, 0 B cloud egress).",
                "builder_system_prompt": "Selfware Micro-App Builder (compact Tier 0, kv=TurboQuantK3V2).",
                "prompt_token_estimate_router": 58,
                "prompt_token_estimate_builder": 96,
                "cloud_egress_bytes": 0
              },
              "cloud_egress_bytes": 0
            }
        """.trimIndent()

        val budget = SelfwareJsonParser.parseCapabilityPromptBudget(promptJson)
        assertEquals("tier0_constrained_4gb", budget.tier)
        assertEquals(KvPrecision.TURBOQUANT_K3V2, budget.kvPrecision)
        assertEquals(2048, budget.maxContextTokens)
        assertEquals(128, budget.maxRouterTokens)
        assertEquals(256, budget.maxBuilderTokens)
        assertEquals(6, budget.maxWidgets)
        assertFalse(budget.allowChainedWorkflows)
        assertFalse(budget.allowMedgemmaClinical)
        assertTrue(budget.builderSystemPrompt.contains("TurboQuantK3V2"))
        assertEquals(0L, budget.cloudEgressBytes)

        val setOk = SelfwareJsonParser.parseSetKvPrecisionResponse(
            """{"ok":true,"kv_precision":"TurboQuantK3V2","kv_precision_cli":"turboquant_k3v2","override_active":true,"compression_vs_f16":5.565,"compression_vs_f32":11.13,"cloud_egress_bytes":0}"""
        )
        assertTrue(setOk.ok)
        assertEquals(KvPrecision.TURBOQUANT_K3V2, setOk.kvPrecision)
        assertEquals("turboquant_k3v2", setOk.kvPrecisionCli)
        assertTrue(setOk.overrideActive)
        assertTrue(setOk.compressionVsF16 > 5.5)
        assertTrue(setOk.compressionVsF32 > 11.0)

        val setErr = SelfwareJsonParser.parseSetKvPrecisionResponse(
            """{"ok":false,"error":"unsupported kv precision 'bad_mode'"}"""
        )
        assertFalse(setErr.ok)
        assertTrue(setErr.error!!.contains("unsupported kv precision"))

        // P2 #1a: parseDeviceProbeReport MUST fail closed on {"ok":false,"error":"..."}, explicit error, or blank JSON
        assertThrows(IllegalArgumentException::class.java) {
            SelfwareJsonParser.parseDeviceProbeReport("   ")
        }
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseDeviceProbeReport("""{"ok":false,"error":"handle destroyed"}""")
        }
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseDeviceProbeReport("""{"error":"probe unavailable"}""")
        }
    }
}
