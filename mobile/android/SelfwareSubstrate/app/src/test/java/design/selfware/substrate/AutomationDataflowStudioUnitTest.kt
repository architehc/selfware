package design.selfware.substrate

import design.selfware.substrate.ui.AutomationAutonomyTier
import design.selfware.substrate.ui.AutomationBlueprintId
import design.selfware.substrate.ui.AutomationDataflowEngine
import design.selfware.substrate.ui.AutomationDataflowGraph
import design.selfware.substrate.ui.AutomationDataflowStudioState
import design.selfware.substrate.ui.AutomationDataflowTokens
import design.selfware.substrate.ui.AutomationDevicePreset
import design.selfware.substrate.ui.AutomationGraphViolation
import design.selfware.substrate.ui.AutomationNode
import design.selfware.substrate.ui.AutomationNodeClass
import design.selfware.substrate.ui.AutomationNodeVariant
import design.selfware.substrate.ui.AutomationPermission
import design.selfware.substrate.ui.DataFlowEdge
import design.selfware.substrate.ui.DataFlowTaintClass
import design.selfware.substrate.ui.DeviceReadinessVerdict
import design.selfware.substrate.ui.DryRunSimulationConfig
import design.selfware.substrate.ui.DryRunStepStatus
import design.selfware.substrate.ui.KvCachePrecision
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM unit test suite mirroring iOS `AutomationDataflowStudioTests.swift` 1:1 to verify
 * bit-exact cross-platform parity for `SADG v1` (`ADG1`–`ADG5`):
 * 1. Kahn cycle rejection, depth <= 8, cooldown >= 60s floor.
 * 2. 4-bit GSQ / TurboQuant KV lock rejecting `Q8_0`/`F16`/`F32`, taint-fence blocking,
 *    prompt injection quarantine, zero-egress lock, and zero `snake_case` plain-language permissions.
 * 3. Deterministic Requirements Rollup across all 4 blueprints & 6 device tiers + low-battery 12% /
 *    Thermal T2 downshift + paired LAN handoff + `L3` biometric enforcement.
 * 4. Global Kill-Switch supremacy, 1-tap Undo (`vN -> vN-1`) restoring exact SHA-256 & `HEARTBEAT.md`,
 *    blueprint cloning, and redacted `toString()`.
 */
class AutomationDataflowStudioUnitTest {

    @Test
    fun adg1AcyclicityCycleRejectionDepthCapAndCooldownFloor() {
        val builtins = AutomationDataflowEngine.builtInBlueprints()
        assertEquals(4, builtins.size)
        assertEquals(4, builtins.map { it.id }.toSet().size)

        for (graph in builtins) {
            val report = AutomationDataflowEngine.validateGraph(graph)
            assertTrue("Built-in blueprint '${graph.id}' must validate cleanly: ${report.violations}", report.isValid)
            assertFalse(report.hasCycle)
            assertEquals(graph.nodes.size, report.topologicalOrder.size)
            assertTrue(report.maxDepth <= AutomationDataflowTokens.MAX_GRAPH_DEPTH)
            assertEquals(64, graph.digestSha256Hex.length)
            for (node in graph.nodes) {
                assertEquals(0, node.cloudEgressBytes)
                assertEquals(0, node.biometricEgressBytes)
                assertEquals(0, node.seedEgressBytes)
                assertTrue(node.kvPrecision.isAllowed4BitLocked)
                if (node.nodeClass == AutomationNodeClass.TRIGGER) {
                    assertTrue(node.cooldownSeconds >= AutomationDataflowTokens.MIN_COOLDOWN_SECONDS)
                }
            }
        }

        // Cycle injection MUST be caught by Kahn's algorithm and fail-closed in Dry-Run
        val baseReceipt = AutomationDataflowEngine.blueprint(AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT)
        val cyclic = baseReceipt.copy(
            edges = baseReceipt.edges + DataFlowEdge(
                id = "e_cycle_attack",
                sourceNodeId = "p_fg270m",
                targetNodeId = "t_receipt_ocr",
                dataSchema = "LoopBack",
                taintClass = DataFlowTaintClass.TRUSTED_LOCAL_VAULT
            )
        )
        val cycleReport = AutomationDataflowEngine.validateGraph(cyclic)
        assertFalse(cycleReport.isValid)
        assertTrue(cycleReport.hasCycle)
        val cycleDryRun = AutomationDataflowEngine.simulateDryRun(
            graph = cyclic,
            config = DryRunSimulationConfig(devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB),
            globalKillSwitchActive = false
        )
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, cycleDryRun.overallStatus)
        assertEquals(0, cycleDryRun.mutationsPerformed)

        // Depth > 8 MUST be rejected
        val deepNodes = (0..9).map { i ->
            AutomationNode(
                id = "n_$i",
                title = "Node $i",
                subtitle = "Hop $i",
                nodeClass = when (i) {
                    0 -> AutomationNodeClass.TRIGGER
                    9 -> AutomationNodeClass.SINK
                    else -> AutomationNodeClass.PROCESSOR
                },
                variant = when (i) {
                    0 -> AutomationNodeVariant.TIME_CRON
                    9 -> AutomationNodeVariant.CANONICAL_MARKDOWN_SYNC
                    else -> AutomationNodeVariant.DETERMINISTIC_ETL
                },
                cooldownSeconds = 60
            )
        }
        val deepEdges = (0 until 9).map { i ->
            DataFlowEdge("e_$i", "n_$i", "n_${i + 1}", "Hop$i", DataFlowTaintClass.TRUSTED_LOCAL_VAULT)
        }
        val deepGraph = AutomationDataflowGraph(
            id = "graph_too_deep",
            blueprintId = AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING,
            name = "Too Deep",
            summary = "9 hops",
            autonomyTier = AutomationAutonomyTier.L1_DRAFT,
            nodes = deepNodes,
            edges = deepEdges
        )
        val deepReport = AutomationDataflowEngine.validateGraph(deepGraph)
        assertFalse(deepReport.isValid)
        assertEquals(9, deepReport.maxDepth)
        assertTrue(deepReport.violations.contains(AutomationGraphViolation.DepthLimitExceeded(9, 8)))

        // Cooldown < 60s MUST be rejected & UI mutator clamps safely at 60s
        val morning = AutomationDataflowEngine.blueprint(AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING)
        val badCooldown = morning.copy(
            nodes = morning.nodes.mapIndexed { idx, n -> if (idx == 0) n.copy(cooldownSeconds = 30) else n }
        )
        val cooldownReport = AutomationDataflowEngine.validateGraph(badCooldown)
        assertFalse(cooldownReport.isValid)
        assertTrue(
            cooldownReport.violations.contains(
                AutomationGraphViolation.CooldownBelowFloor("t_cron_0730", 30, 60)
            )
        )

        var studio = AutomationDataflowStudioState.sampleDeterministicState(
            blueprint = AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT
        )
        studio = studio.adjustTriggerCooldown("t_receipt_ocr", -60)
        assertEquals(60, studio.activeGraph.nodes[0].cooldownSeconds)
    }

    @Test
    fun adg2Adg3KvLockTaintFenceBlockingPromptAttackAndZeroSnakeCasePermissions() {
        // 1. Forbidden KV precisions (Q8_0, F16, F32) MUST be rejected
        for (forbiddenKv in listOf(KvCachePrecision.Q8_0, KvCachePrecision.F16, KvCachePrecision.F32)) {
            assertFalse(forbiddenKv.isAllowed4BitLocked)
            val morning = AutomationDataflowEngine.blueprint(AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING)
            val badKv = morning.copy(
                nodes = morning.nodes.map { n ->
                    if (n.id == "p_lfm3_briefing") n.copy(kvPrecision = forbiddenKv) else n
                }
            )
            val report = AutomationDataflowEngine.validateGraph(badKv)
            assertFalse(report.isValid)
            assertTrue(report.hasForbiddenKvViolation)
            val manifest = AutomationDataflowEngine.computeRequirements(
                badKv,
                DryRunSimulationConfig(devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB)
            )
            assertFalse(manifest.allKvPrecisionsValid)
            assertEquals(DeviceReadinessVerdict.BLOCKED_MISSING_REQUIREMENT, manifest.verdict)
        }

        // 2. Non-zero egress violates ADG3
        val baro = AutomationDataflowEngine.blueprint(AutomationBlueprintId.MIGRAINE_BAROMETER_ALERT)
        val leaky = baro.copy(
            nodes = baro.nodes.mapIndexed { idx, n -> if (idx == 0) n.copy(cloudEgressBytes = 128) else n }
        )
        val leakyReport = AutomationDataflowEngine.validateGraph(leaky)
        assertFalse(leakyReport.isValid)
        assertTrue(
            leakyReport.violations.contains(
                AutomationGraphViolation.NonZeroEgressViolation("t_baro_drop", 128, 0, 0)
            )
        )

        // 3. Disabling Taint Sanitizer Fence on Receipt OCR MUST trigger ADG3 taint-fence bypass & fail-closed
        var studio = AutomationDataflowStudioState.sampleDeterministicState(
            blueprint = AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT,
            devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB
        )
        assertTrue(studio.activeValidation.isValid)
        studio = studio.toggleNodeEnabled("g_taint_quarantine")
        assertFalse(studio.activeValidation.isValid)
        assertTrue(studio.activeValidation.hasTaintFenceViolation)
        assertEquals(DeviceReadinessVerdict.BLOCKED_MISSING_REQUIREMENT, studio.activeRequirements.verdict)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, studio.activeDryRun.overallStatus)
        assertEquals(0, studio.activeDryRun.mutationsPerformed)

        // 4. Prompt injection attack is quarantined fail-closed on Receipt OCR AND Percolator L3
        val ocrAttack = AutomationDataflowEngine.simulateDryRun(
            graph = AutomationDataflowEngine.blueprint(AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT),
            config = DryRunSimulationConfig(
                devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB,
                injectUntrustedPromptAttack = true
            ),
            globalKillSwitchActive = false
        )
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, ocrAttack.overallStatus)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, ocrAttack.traceForNode("g_taint_quarantine")?.status)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, ocrAttack.traceForNode("s_expense_vault")?.status)
        assertEquals(0, ocrAttack.mutationsPerformed)
        assertEquals(0, ocrAttack.ambientCloudEgressBytes)

        val treasuryAttack = AutomationDataflowEngine.simulateDryRun(
            graph = AutomationDataflowEngine.blueprint(AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH),
            config = DryRunSimulationConfig(
                devicePreset = AutomationDevicePreset.FLAGSHIP_8GB,
                injectUntrustedPromptAttack = true,
                biometricApproved = true
            ),
            globalKillSwitchActive = false
        )
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, treasuryAttack.overallStatus)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, treasuryAttack.traceForNode("g_percolator_taint")?.status)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, treasuryAttack.traceForNode("s_treasury_airlock")?.status)
        assertEquals(0, treasuryAttack.mutationsPerformed)

        // 5. Plain-language permissions MUST contain ZERO snake_case ("_")
        for (perm in AutomationPermission.entries) {
            assertFalse(
                "Plain-language permission '${perm.plainLabel}' must not contain snake_case",
                perm.plainLabel.contains("_")
            )
        }
        for (graph in AutomationDataflowEngine.builtInBlueprints()) {
            val manifest = AutomationDataflowEngine.computeRequirements(graph, DryRunSimulationConfig())
            for (entry in manifest.permissions) {
                assertFalse(entry.plainLabel.contains("_"))
                assertFalse(entry.status.displayLabel.contains("_"))
            }
        }
    }

    @Test
    fun requirementsRollupAcrossAllBlueprintsDeviceTiersBatteryThermalAndL3Biometric() {
        assertEquals(6, AutomationDevicePreset.entries.size)

        // Blueprint 1: Receipt OCR (3600 MB peak, 0 MB vision fallback + 320 MB FG-270M)
        val receipt = AutomationDataflowEngine.blueprint(AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT)
        for (preset in listOf(
            AutomationDevicePreset.IPHONE_X_3GB,
            AutomationDevicePreset.COMPACT_4GB_SE,
            AutomationDevicePreset.MIDRANGE_6GB,
            AutomationDevicePreset.FLAGSHIP_8GB
        )) {
            val req = AutomationDataflowEngine.computeRequirements(receipt, DryRunSimulationConfig(devicePreset = preset))
            assertEquals(3600, req.peakRamMb)
            assertEquals(0, req.fallbackPeakRamMb)
            assertEquals(DeviceReadinessVerdict.READY_WITH_FALLBACK, req.verdict)
            assertTrue("p_vision_ocr" in req.downshiftedNodeIds)
            val trace = AutomationDataflowEngine.simulateDryRun(receipt, DryRunSimulationConfig(devicePreset = preset), false)
            assertEquals(DryRunStepStatus.FALLBACK_DOWNSHIFT, trace.overallStatus)
            assertEquals(DryRunStepStatus.FALLBACK_DOWNSHIFT, trace.traceForNode("p_vision_ocr")?.status)
            assertEquals(DryRunStepStatus.PASS, trace.traceForNode("p_fg270m")?.status)
            assertEquals(2, trace.mutationsPerformed)
        }
        val receipt12Gb = AutomationDataflowEngine.computeRequirements(
            receipt,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB)
        )
        assertEquals(DeviceReadinessVerdict.READY_NATIVE, receipt12Gb.verdict)
        val receipt12GbTrace = AutomationDataflowEngine.simulateDryRun(
            receipt,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB),
            false
        )
        assertEquals(DryRunStepStatus.PASS, receipt12GbTrace.overallStatus)
        assertEquals(2, receipt12GbTrace.mutationsPerformed)

        // Blueprint 2: Migraine Barometer Drop
        val baro = AutomationDataflowEngine.blueprint(AutomationBlueprintId.MIGRAINE_BAROMETER_ALERT)
        for (preset in listOf(
            AutomationDevicePreset.IPHONE_X_3GB,
            AutomationDevicePreset.COMPACT_4GB_SE,
            AutomationDevicePreset.MIDRANGE_6GB,
            AutomationDevicePreset.FLAGSHIP_8GB,
            AutomationDevicePreset.ANDROID_16_AVF_12GB
        )) {
            val req = AutomationDataflowEngine.computeRequirements(baro, DryRunSimulationConfig(devicePreset = preset))
            assertEquals(0, req.peakRamMb)
            assertEquals(DeviceReadinessVerdict.READY_NATIVE, req.verdict)
        }
        val baroNoSensor = AutomationDataflowEngine.computeRequirements(
            baro,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.TABLET_4GB_NO_BARO)
        )
        assertEquals(DeviceReadinessVerdict.BLOCKED_MISSING_REQUIREMENT, baroNoSensor.verdict)
        val baroNoSensorTrace = AutomationDataflowEngine.simulateDryRun(
            baro,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.TABLET_4GB_NO_BARO),
            false
        )
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, baroNoSensorTrace.overallStatus)
        assertEquals(0, baroNoSensorTrace.mutationsPerformed)

        // Blueprint 3: Morning 07:30 Briefing (1450 MB LFM3, 320 MB fallback)
        val morning = AutomationDataflowEngine.blueprint(AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING)
        for (smallPreset in listOf(AutomationDevicePreset.IPHONE_X_3GB, AutomationDevicePreset.COMPACT_4GB_SE)) {
            val req = AutomationDataflowEngine.computeRequirements(morning, DryRunSimulationConfig(devicePreset = smallPreset))
            assertEquals(1450, req.peakRamMb)
            assertEquals(320, req.fallbackPeakRamMb)
            assertEquals(DeviceReadinessVerdict.READY_WITH_FALLBACK, req.verdict)
        }
        for (largePreset in listOf(
            AutomationDevicePreset.MIDRANGE_6GB,
            AutomationDevicePreset.FLAGSHIP_8GB,
            AutomationDevicePreset.ANDROID_16_AVF_12GB
        )) {
            val req = AutomationDataflowEngine.computeRequirements(morning, DryRunSimulationConfig(devicePreset = largePreset))
            assertEquals(DeviceReadinessVerdict.READY_NATIVE, req.verdict)
        }

        // Low-Battery 12% Unplugged & Thermal T2 Severe auto-downshift Morning Briefing
        val lowBatReq = AutomationDataflowEngine.computeRequirements(
            morning,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.FLAGSHIP_8GB, lowBattery12PctUnplugged = true)
        )
        assertEquals(DeviceReadinessVerdict.READY_WITH_FALLBACK, lowBatReq.verdict)
        val lowBatTrace = AutomationDataflowEngine.simulateDryRun(
            morning,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.FLAGSHIP_8GB, lowBattery12PctUnplugged = true),
            false
        )
        assertEquals(DryRunStepStatus.FALLBACK_DOWNSHIFT, lowBatTrace.overallStatus)
        assertEquals(DryRunStepStatus.FALLBACK_DOWNSHIFT, lowBatTrace.traceForNode("p_lfm3_briefing")?.status)
        assertEquals(320, lowBatTrace.traceForNode("p_lfm3_briefing")?.effectiveRamMb)

        val thermalReq = AutomationDataflowEngine.computeRequirements(
            morning,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB, thermalT2Severe = true)
        )
        assertEquals(DeviceReadinessVerdict.READY_WITH_FALLBACK, thermalReq.verdict)

        // Disabling fallback on LFM3 on Compact 4 GB SE yields honest REQUIRES_PAIRED_LAN
        var morningNoFallback = AutomationDataflowStudioState.sampleDeterministicState(
            blueprint = AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING,
            devicePreset = AutomationDevicePreset.COMPACT_4GB_SE
        )
        morningNoFallback = morningNoFallback.toggleProcessorFallback("p_lfm3_briefing")
        assertEquals(DeviceReadinessVerdict.REQUIRES_PAIRED_LAN, morningNoFallback.activeRequirements.verdict)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, morningNoFallback.activeDryRun.overallStatus)

        // Blueprint 4: Percolator Guarded Treasury Watch (L3 Biometric)
        val treasury = AutomationDataflowEngine.blueprint(AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH)
        assertTrue(treasury.isSensitiveWalletFlow)
        val treasuryReq = AutomationDataflowEngine.computeRequirements(
            treasury,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.FLAGSHIP_8GB)
        )
        assertEquals(0, treasuryReq.peakRamMb)
        assertEquals(DeviceReadinessVerdict.READY_NATIVE, treasuryReq.verdict)

        val treasuryHeadless = AutomationDataflowEngine.simulateDryRun(
            treasury,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.FLAGSHIP_8GB, biometricApproved = false),
            false
        )
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, treasuryHeadless.overallStatus)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, treasuryHeadless.traceForNode("g_biometric_swpoh1")?.status)
        assertEquals(0, treasuryHeadless.mutationsPerformed)

        val treasurySigned = AutomationDataflowEngine.simulateDryRun(
            treasury,
            DryRunSimulationConfig(devicePreset = AutomationDevicePreset.FLAGSHIP_8GB, biometricApproved = true),
            false
        )
        assertEquals(DryRunStepStatus.PASS, treasurySigned.overallStatus)
        assertEquals(1, treasurySigned.mutationsPerformed)
        assertEquals(0, treasurySigned.biometricEgressBytes)
        assertEquals(0, treasurySigned.seedEgressBytes)
    }

    @Test
    fun killSwitchSupremacyUndoVnToVnMinus1CloneBijectiveHeartbeatAndRedactedToString() {
        var studio = AutomationDataflowStudioState.sampleDeterministicState(
            blueprint = AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH,
            devicePreset = AutomationDevicePreset.ANDROID_16_AVF_12GB
        )
        studio = studio.copy(simulationConfig = studio.simulationConfig.copy(biometricApproved = true))
        assertEquals(DryRunStepStatus.PASS, studio.activeDryRun.overallStatus)

        // Global Kill-Switch overrides ALL blueprints unconditionally (ADG5)
        studio = studio.toggleGlobalKillSwitch()
        assertTrue(studio.globalKillSwitchActive)
        for (bp in AutomationBlueprintId.entries) {
            studio = studio.selectBlueprint(bp)
            assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, studio.activeDryRun.overallStatus)
            assertEquals(0, studio.activeDryRun.mutationsPerformed)
            assertTrue(studio.activeHeartbeatMarkdown.contains("global_kill_switch: ON (ALL PAUSED)"))
        }
        studio = studio.toggleGlobalKillSwitch()
        assertFalse(studio.globalKillSwitchActive)

        // 1-Tap Editing + 1-Tap Undo (v1 -> v2 -> v3 -> v2 -> v1) restores exact SHA-256 & HEARTBEAT.md
        studio = studio.selectBlueprint(AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING)
        val v1Digest = studio.activeGraph.digestSha256Hex
        val v1Heartbeat = studio.activeHeartbeatMarkdown
        assertEquals(1, studio.activeGraph.revision)
        assertFalse(studio.canUndoActiveGraph)

        studio = studio.adjustTriggerCooldown("t_cron_0730", 60)
        assertEquals(2, studio.activeGraph.revision)
        assertEquals(3660, studio.activeGraph.nodes[0].cooldownSeconds)
        assertNotEquals(v1Digest, studio.activeGraph.digestSha256Hex)
        assertTrue(studio.activeHeartbeatMarkdown.contains("Cooldown Floor: 3660s"))
        assertEquals("Undo v2 -> v1", studio.undoButtonLabel)

        val v2Digest = studio.activeGraph.digestSha256Hex
        studio = studio.toggleActiveGraphPaused()
        assertEquals(3, studio.activeGraph.revision)
        assertTrue(studio.activeGraph.isPaused)
        assertEquals(DryRunStepStatus.BLOCKED_FAIL_CLOSED, studio.activeDryRun.overallStatus)
        assertTrue(studio.activeHeartbeatMarkdown.contains("flow_state: PAUSED"))

        // Undo v3 -> v2
        studio = studio.undoLastEdit()
        assertEquals(2, studio.activeGraph.revision)
        assertFalse(studio.activeGraph.isPaused)
        assertEquals(v2Digest, studio.activeGraph.digestSha256Hex)

        // Undo v2 -> v1 (exact byte-for-byte SHA-256 & HEARTBEAT.md restored!)
        studio = studio.undoLastEdit()
        assertEquals(1, studio.activeGraph.revision)
        assertEquals(v1Digest, studio.activeGraph.digestSha256Hex)
        assertEquals(v1Heartbeat, studio.activeHeartbeatMarkdown)
        assertFalse(studio.canUndoActiveGraph)

        // Clone blueprint
        val countBefore = studio.graphs.size
        studio = studio.cloneActiveGraph()
        assertEquals(countBefore + 1, studio.graphs.size)
        assertEquals(1, studio.activeGraph.revision)

        // Redacted toString() never exposes vault secrets
        assertTrue(studio.toString().contains("[REDACTED_VAULT_DATA]"))
        assertTrue(studio.activeGraph.toString().contains("[REDACTED_VAULT_DATA]"))
        assertTrue(studio.activeGraph.nodes[0].toString().contains("[REDACTED_SECRETS]"))
        assertEquals("0\u00A0B", AutomationDataflowTokens.ZERO_BYTES_NBSP)

        // Verify bit-exact cross-platform SHA-256 golden digests (1:1 identical to iOS Swift!)
        val expectedGoldenDigests = mapOf(
            AutomationBlueprintId.RECEIPT_OCR_EXPENSE_VAULT to "dfef8fb1a8e7b9126060cf543e22cc5af9110630ec29999864660d13e3972c9d",
            AutomationBlueprintId.MIGRAINE_BAROMETER_ALERT to "8fc5bd5e38d792652fde1d17595e6524b82ae27e583356326325199a039c5a17",
            AutomationBlueprintId.MORNING_SOVEREIGN_BRIEFING to "339907a2ed1d5a4e5e0938fe96c86c13b4427c8684837eda234d4ebbc136de53",
            AutomationBlueprintId.PERCOLATOR_TREASURY_WATCH to "f33b651376de934127f021e5d32527efa2422f2cd74534a0692682ca8167db0d"
        )
        for (bp in AutomationBlueprintId.entries) {
            val graph = AutomationDataflowEngine.blueprint(bp)
            assertEquals(
                "Bit-exact cross-platform SHA-256 mismatch for blueprint '${bp.wireName}'",
                expectedGoldenDigests[bp],
                graph.digestSha256Hex
            )
        }
    }
}
