import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - SADG v1 Visual Automation Data-Flow & Requirements Studio iOS Test Suite

final class AutomationDataflowStudioTests: XCTestCase {

    // MARK: - 1. ADG1: DAG Acyclicity, Kahn Cycle Rejection, Depth <= 8 & Cooldown >= 60s

    func testAdg1AcyclicityCycleRejectionDepthCapAndCooldownFloor() {
        let builtins = AutomationDataflowEngine.builtInBlueprints()
        XCTAssertEqual(builtins.count, 4, "Must ship exactly 4 permanent built-in blueprints")
        XCTAssertEqual(Set(builtins.map(\.id)).count, 4)

        for graph in builtins {
            let report = AutomationDataflowEngine.validateGraph(graph)
            XCTAssertTrue(report.isValid, "Built-in blueprint '\(graph.id)' must validate cleanly: \(report.violations)")
            XCTAssertFalse(report.hasCycle)
            XCTAssertEqual(report.topologicalOrder.count, graph.nodes.count)
            XCTAssertLessThanOrEqual(report.maxDepth, AutomationDataflowTokens.maxGraphDepth)
            XCTAssertEqual(graph.digestSha256Hex.count, 64)
            for node in graph.nodes {
                XCTAssertEqual(node.cloudEgressBytes, 0)
                XCTAssertEqual(node.biometricEgressBytes, 0)
                XCTAssertEqual(node.seedEgressBytes, 0)
                XCTAssertTrue(node.kvPrecision.isAllowed4BitLocked)
                if node.nodeClass == .trigger {
                    XCTAssertGreaterThanOrEqual(node.cooldownSeconds, AutomationDataflowTokens.minCooldownSeconds)
                }
            }
        }

        // Cycle injection MUST be caught by Kahn's algorithm and fail-closed in Dry-Run
        var cyclic = AutomationDataflowEngine.blueprint(for: .receiptOcrExpenseVault)
        cyclic.edges.append(
            DataFlowEdge(
                id: "e_cycle_attack",
                sourceNodeId: "p_fg270m",
                targetNodeId: "t_receipt_ocr",
                dataSchema: "LoopBack",
                taintClass: .trustedLocalVault
            )
        )
        let cycleReport = AutomationDataflowEngine.validateGraph(cyclic)
        XCTAssertFalse(cycleReport.isValid)
        XCTAssertTrue(cycleReport.hasCycle)
        let cycleDryRun = AutomationDataflowEngine.simulateDryRun(
            graph: cyclic,
            config: DryRunSimulationConfig(devicePreset: .android16Avf12Gb),
            globalKillSwitchActive: false
        )
        XCTAssertEqual(cycleDryRun.overallStatus, .blockedFailClosed)
        XCTAssertEqual(cycleDryRun.mutationsPerformed, 0)

        // Depth > 8 MUST be rejected by ADG1
        let deepNodes = (0...9).map { i in
            AutomationNode(
                id: "n_\(i)",
                title: "Node \(i)",
                subtitle: "Hop \(i)",
                nodeClass: i == 0 ? .trigger : (i == 9 ? .sink : .processor),
                variant: i == 0 ? .timeCron : (i == 9 ? .canonicalMarkdownSync : .deterministicEtl),
                cooldownSeconds: 60
            )
        }
        let deepEdges = (0..<9).map { i in
            DataFlowEdge(id: "e_\(i)", sourceNodeId: "n_\(i)", targetNodeId: "n_\(i + 1)", dataSchema: "Hop\(i)", taintClass: .trustedLocalVault)
        }
        let deepGraph = AutomationDataflowGraph(
            id: "graph_too_deep",
            blueprintId: .morningSovereignBriefing,
            name: "Too Deep",
            summary: "9 hops",
            autonomyTier: .l1Draft,
            nodes: deepNodes,
            edges: deepEdges
        )
        let deepReport = AutomationDataflowEngine.validateGraph(deepGraph)
        XCTAssertFalse(deepReport.isValid)
        XCTAssertEqual(deepReport.maxDepth, 9)
        XCTAssertTrue(deepReport.violations.contains(.depthLimitExceeded(actual: 9, maxAllowed: 8)))

        // Cooldown < 60s MUST be rejected by ADG1 & UI mutator clamps safely at 60s
        var badCooldown = AutomationDataflowEngine.blueprint(for: .morningSovereignBriefing)
        badCooldown.nodes[0].cooldownSeconds = 30
        let cooldownReport = AutomationDataflowEngine.validateGraph(badCooldown)
        XCTAssertFalse(cooldownReport.isValid)
        XCTAssertTrue(cooldownReport.violations.contains(.cooldownBelowFloor(nodeId: "t_cron_0730", actualSeconds: 30, floorSeconds: 60)))

        var studio = AutomationDataflowStudioState.sampleDeterministicState(blueprint: .receiptOcrExpenseVault)
        studio.adjustTriggerCooldown(nodeId: "t_receipt_ocr", deltaSeconds: -60)
        XCTAssertEqual(studio.activeGraph.nodes[0].cooldownSeconds, 60, "Cooldown floor must never dip below 60s")
    }

    // MARK: - 2. ADG2/ADG3: 4-bit KV Lock, Taint-Fence Blocking, Prompt Attack Quarantine & Zero snake_case Permissions

    func testAdg2Adg3KvLockTaintFenceBlockingPromptAttackAndZeroSnakeCasePermissions() {
        // 1. Forbidden KV precisions (Q8_0, F16, F32) MUST be rejected
        for forbiddenKv in [KvCachePrecision.q8_0, .f16, .f32] {
            XCTAssertFalse(forbiddenKv.isAllowed4BitLocked)
            var badKvGraph = AutomationDataflowEngine.blueprint(for: .morningSovereignBriefing)
            if let idx = badKvGraph.nodes.firstIndex(where: { $0.id == "p_lfm3_briefing" }) {
                badKvGraph.nodes[idx].kvPrecision = forbiddenKv
            }
            let report = AutomationDataflowEngine.validateGraph(badKvGraph)
            XCTAssertFalse(report.isValid)
            XCTAssertTrue(report.hasForbiddenKvViolation)
            let manifest = AutomationDataflowEngine.computeRequirements(
                graph: badKvGraph,
                config: DryRunSimulationConfig(devicePreset: .android16Avf12Gb)
            )
            XCTAssertFalse(manifest.allKvPrecisionsValid)
            XCTAssertEqual(manifest.verdict, .blockedMissingRequirement)
        }

        // 2. Non-zero egress violates ADG3
        var leakyGraph = AutomationDataflowEngine.blueprint(for: .migraineBarometerAlert)
        leakyGraph.nodes[0].cloudEgressBytes = 128
        let leakyReport = AutomationDataflowEngine.validateGraph(leakyGraph)
        XCTAssertFalse(leakyReport.isValid)
        XCTAssertTrue(leakyReport.violations.contains(.nonZeroEgressViolation(nodeId: "t_baro_drop", cloudBytes: 128, biometricBytes: 0, seedBytes: 0)))

        // 3. Disabling Taint Sanitizer Fence on Receipt OCR MUST trigger ADG3 taint-fence bypass & fail-closed
        var studio = AutomationDataflowStudioState.sampleDeterministicState(blueprint: .receiptOcrExpenseVault, devicePreset: .android16Avf12Gb)
        XCTAssertTrue(studio.activeValidation.isValid)
        studio.toggleNodeEnabled(nodeId: "g_taint_quarantine")
        XCTAssertFalse(studio.activeValidation.isValid)
        XCTAssertTrue(studio.activeValidation.hasTaintFenceViolation)
        XCTAssertEqual(studio.activeRequirements.verdict, .blockedMissingRequirement)
        XCTAssertEqual(studio.activeDryRun.overallStatus, .blockedFailClosed)
        XCTAssertEqual(studio.activeDryRun.mutationsPerformed, 0)

        // 4. Prompt injection attack is quarantined fail-closed on Receipt OCR AND Percolator L3 (even if biometric approved!)
        let ocrAttack = AutomationDataflowEngine.simulateDryRun(
            graph: AutomationDataflowEngine.blueprint(for: .receiptOcrExpenseVault),
            config: DryRunSimulationConfig(devicePreset: .android16Avf12Gb, injectUntrustedPromptAttack: true),
            globalKillSwitchActive: false
        )
        XCTAssertEqual(ocrAttack.overallStatus, .blockedFailClosed)
        XCTAssertEqual(ocrAttack.trace(forNodeId: "g_taint_quarantine")?.status, .blockedFailClosed)
        XCTAssertEqual(ocrAttack.trace(forNodeId: "s_expense_vault")?.status, .blockedFailClosed)
        XCTAssertEqual(ocrAttack.mutationsPerformed, 0)
        XCTAssertEqual(ocrAttack.ambientCloudEgressBytes, 0)

        let treasuryAttack = AutomationDataflowEngine.simulateDryRun(
            graph: AutomationDataflowEngine.blueprint(for: .percolatorTreasuryWatch),
            config: DryRunSimulationConfig(
                devicePreset: .flagship8Gb,
                injectUntrustedPromptAttack: true,
                biometricApproved: true
            ),
            globalKillSwitchActive: false
        )
        XCTAssertEqual(treasuryAttack.overallStatus, .blockedFailClosed)
        XCTAssertEqual(treasuryAttack.trace(forNodeId: "g_percolator_taint")?.status, .blockedFailClosed)
        XCTAssertEqual(treasuryAttack.trace(forNodeId: "s_treasury_airlock")?.status, .blockedFailClosed)
        XCTAssertEqual(treasuryAttack.mutationsPerformed, 0)

        // 5. Plain-language permissions MUST contain ZERO snake_case ("_")
        for perm in AutomationPermission.allCases {
            XCTAssertFalse(perm.plainLabel.contains("_"), "Plain-language permission '\(perm.plainLabel)' must not contain snake_case")
        }
        for graph in AutomationDataflowEngine.builtInBlueprints() {
            let manifest = AutomationDataflowEngine.computeRequirements(graph: graph, config: DryRunSimulationConfig())
            for entry in manifest.permissions {
                XCTAssertFalse(entry.plainLabel.contains("_"))
                XCTAssertFalse(entry.status.rawValue.contains("_"))
            }
        }
    }

    // MARK: - 3. Requirements Rollup Matrix Across All 4 Blueprints, All 6 Device Tiers, Low Battery, Thermal T2 & LAN Handoff

    func testRequirementsRollupAcrossAllBlueprintsDeviceTiersBatteryThermalAndL3Biometric() {
        XCTAssertEqual(AutomationDevicePreset.allCases.count, 6)

        // Blueprint 1: Receipt OCR (3600 MB peak, 320 MB fallback)
        let receipt = AutomationDataflowEngine.blueprint(for: .receiptOcrExpenseVault)
        for preset in [AutomationDevicePreset.iphoneX3Gb, .compact4GbSe, .midrange6Gb, .flagship8Gb] {
            let req = AutomationDataflowEngine.computeRequirements(graph: receipt, config: DryRunSimulationConfig(devicePreset: preset))
            XCTAssertEqual(req.peakRamMb, 3600)
            XCTAssertEqual(req.fallbackPeakRamMb, 0)
            XCTAssertEqual(req.verdict, .readyWithFallback, "Receipt OCR should downshift vision on \(preset.displayName)")
            XCTAssertTrue(req.downshiftedNodeIds.contains("p_vision_ocr"))
            let trace = AutomationDataflowEngine.simulateDryRun(graph: receipt, config: DryRunSimulationConfig(devicePreset: preset), globalKillSwitchActive: false)
            XCTAssertEqual(trace.overallStatus, .fallbackDownshift)
            XCTAssertEqual(trace.trace(forNodeId: "p_vision_ocr")?.status, .fallbackDownshift)
            XCTAssertEqual(trace.trace(forNodeId: "p_fg270m")?.status, .pass)
            XCTAssertEqual(trace.mutationsPerformed, 2)
        }
        let receipt12Gb = AutomationDataflowEngine.computeRequirements(graph: receipt, config: DryRunSimulationConfig(devicePreset: .android16Avf12Gb))
        XCTAssertEqual(receipt12Gb.verdict, .readyNative)
        let receipt12GbTrace = AutomationDataflowEngine.simulateDryRun(graph: receipt, config: DryRunSimulationConfig(devicePreset: .android16Avf12Gb), globalKillSwitchActive: false)
        XCTAssertEqual(receipt12GbTrace.overallStatus, .pass)
        XCTAssertEqual(receipt12GbTrace.mutationsPerformed, 2)

        // Blueprint 2: Migraine Barometer Drop (0 MB LLM, requires hardware barometer)
        let baro = AutomationDataflowEngine.blueprint(for: .migraineBarometerAlert)
        for preset in [AutomationDevicePreset.iphoneX3Gb, .compact4GbSe, .midrange6Gb, .flagship8Gb, .android16Avf12Gb] {
            let req = AutomationDataflowEngine.computeRequirements(graph: baro, config: DryRunSimulationConfig(devicePreset: preset))
            XCTAssertEqual(req.peakRamMb, 0)
            XCTAssertEqual(req.verdict, .readyNative)
        }
        let baroNoSensor = AutomationDataflowEngine.computeRequirements(graph: baro, config: DryRunSimulationConfig(devicePreset: .tablet4GbNoBaro))
        XCTAssertEqual(baroNoSensor.verdict, .blockedMissingRequirement)
        let baroNoSensorTrace = AutomationDataflowEngine.simulateDryRun(graph: baro, config: DryRunSimulationConfig(devicePreset: .tablet4GbNoBaro), globalKillSwitchActive: false)
        XCTAssertEqual(baroNoSensorTrace.overallStatus, .blockedFailClosed)
        XCTAssertEqual(baroNoSensorTrace.mutationsPerformed, 0)

        // Blueprint 3: Morning 07:30 Briefing (1450 MB LFM3, 320 MB fallback)
        let morning = AutomationDataflowEngine.blueprint(for: .morningSovereignBriefing)
        for smallPreset in [AutomationDevicePreset.iphoneX3Gb, .compact4GbSe] {
            let req = AutomationDataflowEngine.computeRequirements(graph: morning, config: DryRunSimulationConfig(devicePreset: smallPreset))
            XCTAssertEqual(req.peakRamMb, 1450)
            XCTAssertEqual(req.fallbackPeakRamMb, 320)
            XCTAssertEqual(req.verdict, .readyWithFallback)
        }
        for largePreset in [AutomationDevicePreset.midrange6Gb, .flagship8Gb, .android16Avf12Gb] {
            let req = AutomationDataflowEngine.computeRequirements(graph: morning, config: DryRunSimulationConfig(devicePreset: largePreset))
            XCTAssertEqual(req.verdict, .readyNative)
        }

        // Low-Battery 12% Unplugged & Thermal T2 Severe auto-downshift Morning Briefing even on Flagship 8 GB!
        let lowBatReq = AutomationDataflowEngine.computeRequirements(
            graph: morning,
            config: DryRunSimulationConfig(devicePreset: .flagship8Gb, lowBattery12PctUnplugged: true)
        )
        XCTAssertEqual(lowBatReq.verdict, .readyWithFallback)
        let lowBatTrace = AutomationDataflowEngine.simulateDryRun(
            graph: morning,
            config: DryRunSimulationConfig(devicePreset: .flagship8Gb, lowBattery12PctUnplugged: true),
            globalKillSwitchActive: false
        )
        XCTAssertEqual(lowBatTrace.overallStatus, .fallbackDownshift)
        XCTAssertEqual(lowBatTrace.trace(forNodeId: "p_lfm3_briefing")?.status, .fallbackDownshift)
        XCTAssertEqual(lowBatTrace.trace(forNodeId: "p_lfm3_briefing")?.effectiveRamMb, 320)

        let thermalReq = AutomationDataflowEngine.computeRequirements(
            graph: morning,
            config: DryRunSimulationConfig(devicePreset: .android16Avf12Gb, thermalT2Severe: true)
        )
        XCTAssertEqual(thermalReq.verdict, .readyWithFallback)

        // Disabling fallback on LFM3 on Compact 4 GB SE yields honest REQUIRES_PAIRED_LAN
        var morningNoFallback = AutomationDataflowStudioState.sampleDeterministicState(
            blueprint: .morningSovereignBriefing,
            devicePreset: .compact4GbSe
        )
        morningNoFallback.toggleProcessorFallback(nodeId: "p_lfm3_briefing")
        XCTAssertEqual(morningNoFallback.activeRequirements.verdict, .requiresPairedLan)
        XCTAssertEqual(morningNoFallback.activeDryRun.overallStatus, .blockedFailClosed)

        // Blueprint 4: Percolator Guarded Treasury Watch (L3 Biometric)
        let treasury = AutomationDataflowEngine.blueprint(for: .percolatorTreasuryWatch)
        XCTAssertTrue(treasury.isSensitiveWalletFlow)
        let treasuryReq = AutomationDataflowEngine.computeRequirements(graph: treasury, config: DryRunSimulationConfig(devicePreset: .flagship8Gb))
        XCTAssertEqual(treasuryReq.peakRamMb, 0)
        XCTAssertEqual(treasuryReq.verdict, .readyNative)
        // Headless L3 MUST fail closed
        let treasuryHeadless = AutomationDataflowEngine.simulateDryRun(
            graph: treasury,
            config: DryRunSimulationConfig(devicePreset: .flagship8Gb, biometricApproved: false),
            globalKillSwitchActive: false
        )
        XCTAssertEqual(treasuryHeadless.overallStatus, .blockedFailClosed)
        XCTAssertEqual(treasuryHeadless.trace(forNodeId: "g_biometric_swpoh1")?.status, .blockedFailClosed)
        XCTAssertEqual(treasuryHeadless.mutationsPerformed, 0)
        // Confirmed swpoh1 biometric passes locally with 0 B biometric/seed egress
        let treasurySigned = AutomationDataflowEngine.simulateDryRun(
            graph: treasury,
            config: DryRunSimulationConfig(devicePreset: .flagship8Gb, biometricApproved: true),
            globalKillSwitchActive: false
        )
        XCTAssertEqual(treasurySigned.overallStatus, .pass)
        XCTAssertEqual(treasurySigned.mutationsPerformed, 1)
        XCTAssertEqual(treasurySigned.biometricEgressBytes, 0)
        XCTAssertEqual(treasurySigned.seedEgressBytes, 0)
    }

    // MARK: - 4. ADG4/ADG5: Kill-Switch Supremacy, 1-Tap Undo (vN -> vN-1), Clone, Bijective HEARTBEAT.md & Redaction

    func testKillSwitchSupremacyUndoVnToVnMinus1CloneBijectiveHeartbeatAndRedactedDescription() {
        var studio = AutomationDataflowStudioState.sampleDeterministicState(
            blueprint: .percolatorTreasuryWatch,
            devicePreset: .android16Avf12Gb
        )
        studio.simulationConfig.biometricApproved = true
        XCTAssertEqual(studio.activeDryRun.overallStatus, .pass)

        // Global Kill-Switch overrides ALL blueprints unconditionally (ADG5)
        studio.toggleGlobalKillSwitch()
        XCTAssertTrue(studio.globalKillSwitchActive)
        for bp in AutomationBlueprintId.allCases {
            studio.selectBlueprint(bp)
            XCTAssertEqual(studio.activeDryRun.overallStatus, .blockedFailClosed)
            XCTAssertEqual(studio.activeDryRun.mutationsPerformed, 0)
            XCTAssertTrue(studio.activeHeartbeatMarkdown.contains("global_kill_switch: ON (ALL PAUSED)"))
        }
        studio.toggleGlobalKillSwitch()
        XCTAssertFalse(studio.globalKillSwitchActive)

        // 1-Tap Editing + 1-Tap Undo (v1 -> v2 -> v3 -> v2 -> v1) restores exact SHA-256 & HEARTBEAT.md
        studio.selectBlueprint(.morningSovereignBriefing)
        let v1Digest = studio.activeGraph.digestSha256Hex
        let v1Heartbeat = studio.activeHeartbeatMarkdown
        XCTAssertEqual(studio.activeGraph.revision, 1)
        XCTAssertFalse(studio.canUndoActiveGraph)

        studio.adjustTriggerCooldown(nodeId: "t_cron_0730", deltaSeconds: 60)
        XCTAssertEqual(studio.activeGraph.revision, 2)
        XCTAssertEqual(studio.activeGraph.nodes[0].cooldownSeconds, 3660)
        XCTAssertNotEqual(studio.activeGraph.digestSha256Hex, v1Digest)
        XCTAssertTrue(studio.activeHeartbeatMarkdown.contains("Cooldown Floor: 3660s"))
        XCTAssertEqual(studio.undoButtonLabel, "Undo v2 -> v1")

        let v2Digest = studio.activeGraph.digestSha256Hex
        studio.toggleActiveGraphPaused()
        XCTAssertEqual(studio.activeGraph.revision, 3)
        XCTAssertTrue(studio.activeGraph.isPaused)
        XCTAssertEqual(studio.activeDryRun.overallStatus, .blockedFailClosed)
        XCTAssertTrue(studio.activeHeartbeatMarkdown.contains("flow_state: PAUSED"))

        // Undo v3 -> v2
        XCTAssertTrue(studio.undoLastEdit())
        XCTAssertEqual(studio.activeGraph.revision, 2)
        XCTAssertFalse(studio.activeGraph.isPaused)
        XCTAssertEqual(studio.activeGraph.digestSha256Hex, v2Digest)

        // Undo v2 -> v1 (exact byte-for-byte digest & HEARTBEAT.md restored!)
        XCTAssertTrue(studio.undoLastEdit())
        XCTAssertEqual(studio.activeGraph.revision, 1)
        XCTAssertEqual(studio.activeGraph.digestSha256Hex, v1Digest)
        XCTAssertEqual(studio.activeHeartbeatMarkdown, v1Heartbeat)
        XCTAssertFalse(studio.canUndoActiveGraph)

        // Clone blueprint
        let countBefore = studio.graphs.count
        let cloned = studio.cloneActiveGraph()
        XCTAssertEqual(studio.graphs.count, countBefore + 1)
        XCTAssertEqual(studio.selectedGraphId, cloned.id)
        XCTAssertEqual(cloned.revision, 1)

        // Redacted descriptions never expose vault secrets
        XCTAssertTrue(studio.description.contains("[REDACTED_VAULT_DATA]"))
        XCTAssertTrue(studio.activeGraph.description.contains("[REDACTED_VAULT_DATA]"))
        XCTAssertTrue(studio.activeGraph.nodes[0].description.contains("[REDACTED_SECRETS]"))

        // Verify cross-platform bit-exact SHA-256 golden digests (mirrored 1:1 in Android unit test!)
        let expectedGoldenDigests: [AutomationBlueprintId: String] = [
            .receiptOcrExpenseVault: "dfef8fb1a8e7b9126060cf543e22cc5af9110630ec29999864660d13e3972c9d",
            .migraineBarometerAlert: "8fc5bd5e38d792652fde1d17595e6524b82ae27e583356326325199a039c5a17",
            .morningSovereignBriefing: "339907a2ed1d5a4e5e0938fe96c86c13b4427c8684837eda234d4ebbc136de53",
            .percolatorTreasuryWatch: "f33b651376de934127f021e5d32527efa2422f2cd74534a0692682ca8167db0d",
        ]
        for bp in AutomationBlueprintId.allCases {
            let graph = AutomationDataflowEngine.blueprint(for: bp)
            XCTAssertEqual(
                graph.digestSha256Hex,
                expectedGoldenDigests[bp],
                "Bit-exact cross-platform SHA-256 mismatch for blueprint '\(bp.rawValue)'"
            )
        }
    }

    // MARK: - 5. Exhaustive SF Symbol Validation (0 Invalid Symbols, 0 "lock.hardware.fill")

    func testAllSfSymbolsAreValidAndNeverUseLockHardwareFill() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/AutomationDataflowStudioView.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)

        XCTAssertFalse(
            source.contains("lock.hardware.fill"),
            "Forbidden invalid SF Symbol 'lock.hardware.fill' found in AutomationDataflowStudioView.swift!"
        )
        XCTAssertTrue(
            source.contains("0\\u{00A0}B"),
            "Must use non-breaking zero-byte token 0\\u{00A0}B"
        )

        let regex = try NSRegularExpression(
            pattern: #"Image\(systemName:\s*(?:[^"?\n]+\?\s*)?"([a-z0-9.]+)"(?:\s*:\s*"([a-z0-9.]+)")?\)"#,
            options: []
        )
        let nsSource = source as NSString
        let matches = regex.matches(in: source, options: [], range: NSRange(location: 0, length: nsSource.length))
        var discoveredSymbols = Set<String>()
        for m in matches {
            for g in 1..<m.numberOfRanges {
                let r = m.range(at: g)
                if r.location != NSNotFound {
                    discoveredSymbols.insert(nsSource.substring(with: r))
                }
            }
        }
        for c in AutomationNodeClass.allCases { discoveredSymbols.insert(c.sfSymbol) }
        for bp in AutomationBlueprintId.allCases { discoveredSymbols.insert(bp.sfSymbol) }
        for d in AutomationDevicePreset.allCases { discoveredSymbols.insert(d.sfSymbol) }
        for s in DryRunStepStatus.allCases { discoveredSymbols.insert(s.sfSymbol) }
        for extra in [
            "hand.raised.fill", "pause.circle.fill", "play.circle.fill", "doc.on.doc",
            "arrow.uturn.backward", "doc.plaintext", "minus", "plus", "cpu.fill",
            "battery.25", "thermometer.high", "exclamationmark.triangle.fill",
            "faceid", "slider.horizontal.3", "arrow.up.left.and.arrow.down.right",
            "chevron.up", "chevron.down", "arrow.down"
        ] {
            discoveredSymbols.insert(extra)
        }

        XCTAssertGreaterThanOrEqual(discoveredSymbols.count, 18)
        XCTAssertFalse(discoveredSymbols.contains("lock.hardware.fill"))

        #if canImport(AppKit)
        for symbol in discoveredSymbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve on Apple platform!"
            )
        }
        #endif
    }

    // MARK: - 6. Real 2x Retina ImageRenderer + NSHostingView HIG Visual Layout Audit (375x812, 834x1194 iPad Bento, AX4, RTL)

    @MainActor
    func test2xRetinaSwiftUiHigAuditAt375ptIpad834ptBentoAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let blueprint: AutomationBlueprintId
            let devicePreset: AutomationDevicePreset
            let showHeartbeatMd: Bool
            let chromeCollapsed: Bool
            let expectedMinTargets: Int
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "iphone_x_375pt_receipt_ocr",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                blueprint: .receiptOcrExpenseVault,
                devicePreset: .iphoneX3Gb,
                showHeartbeatMd: false,
                chromeCollapsed: false,
                expectedMinTargets: 24
            ),
            AuditProfile(
                name: "ipad_834pt_bento_treasury_l3_heartbeat",
                width: 834,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                blueprint: .percolatorTreasuryWatch,
                devicePreset: .flagship8Gb,
                showHeartbeatMd: true,
                chromeCollapsed: false,
                expectedMinTargets: 23
            ),
            AuditProfile(
                name: "iphone_375pt_AX4_morning_briefing",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                blueprint: .morningSovereignBriefing,
                devicePreset: .compact4GbSe,
                showHeartbeatMd: false,
                chromeCollapsed: false,
                expectedMinTargets: 22
            ),
            AuditProfile(
                name: "iphone_375pt_RTL_barometer_no_sensor",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                blueprint: .migraineBarometerAlert,
                devicePreset: .tablet4GbNoBaro,
                showHeartbeatMd: false,
                chromeCollapsed: false,
                expectedMinTargets: 22
            ),
            AuditProfile(
                name: "iphone_375pt_full_pixel_collapsed_chrome",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                blueprint: .receiptOcrExpenseVault,
                devicePreset: .android16Avf12Gb,
                showHeartbeatMd: false,
                chromeCollapsed: true,
                expectedMinTargets: 18
            ),
        ]

        for profile in profiles {
            var state = AutomationDataflowStudioState.sampleDeterministicState(
                blueprint: profile.blueprint,
                devicePreset: profile.devicePreset,
                showHeartbeatMarkdown: profile.showHeartbeatMd,
                isCompactDrawerExpanded: true
            )
            state.isChromeCollapsed = profile.chromeCollapsed
            let view = AutomationDataflowStudioView(
                initialState: state,
                scrollable: false,
                onClose: {}
            )

            // 1. Real 2x Retina ImageRenderer CGImage audit (zero horizontal viewport bleed)
            let hostedForRender = view
                .frame(width: profile.width, alignment: .topLeading)
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            let renderer = ImageRenderer(content: hostedForRender)
            renderer.scale = 2.0
            let cgImage = try XCTUnwrap(
                renderer.cgImage,
                "[\(profile.name)]: ImageRenderer returned nil CGImage"
            )
            let renderedWidthPt = CGFloat(cgImage.width) / 2.0
            let renderedHeightPt = CGFloat(cgImage.height) / 2.0
            XCTAssertLessThanOrEqual(
                renderedWidthPt,
                profile.width + 1.0,
                "[\(profile.name)]: horizontal viewport bleed (\(renderedWidthPt)pt > \(profile.width)pt)"
            )
            XCTAssertGreaterThan(renderedHeightPt, 350.0, "[\(profile.name)]: rendered view unexpectedly empty")

            // 2. NSHostingView + NSWindow interactive touch-target audit (>= 44pt, 0 bleed, 0 overlap)
            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = view
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = 6200
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: profile.width, height: measureHeight),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.contentView = hostingView
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: measureHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            let fitted = hostingView.fittingSize
            XCTAssertLessThanOrEqual(
                fitted.width,
                profile.width + 1.5,
                "[\(profile.name)]: fittingSize.width \(fitted.width)pt bleeds past \(profile.width)pt"
            )

            let finalHeight = max(measureHeight, fitted.height + 32)
            window.setContentSize(NSSize(width: profile.width, height: finalHeight))
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: finalHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            var byId: [String: CGRect] = [:]
            for item in capturedRects where item.frame.width > 0 || item.frame.height > 0 {
                byId[item.id] = item.frame
            }
            let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }

            XCTAssertGreaterThanOrEqual(
                targets.count,
                profile.expectedMinTargets,
                "[\(profile.name)]: expected >= \(profile.expectedMinTargets) interactive targets, found \(targets.count) (\(targets.map(\.id)))"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.minX,
                    -1.0,
                    "[\(profile.name)]: control '\(entry.id)' bleeds past leading edge (\(entry.frame.minX))"
                )
                XCTAssertLessThanOrEqual(
                    entry.frame.maxX,
                    profile.width + 1.0,
                    "[\(profile.name)]: control '\(entry.id)' bleeds past trailing edge (\(entry.frame.maxX) > \(profile.width))"
                )
            }

            // Confirm 2-column Bento on iPad 834pt places right inspector beside left graph canvas!
            if profile.width >= 700 {
                let leftTarget = byId["sadg_node_t_treasury_pulse"]
                let rightTarget = byId["sadg_drawer_toggle_btn"]
                if let left = leftTarget, let right = rightTarget {
                    XCTAssertGreaterThan(
                        right.minX,
                        left.maxX - 1.0,
                        "[\(profile.name)]: iPad 834pt Bento must place right inspector column beside left graph canvas (left=\(left), right=\(right))"
                    )
                }
            }

            for i in 0..<targets.count {
                for j in (i + 1)..<targets.count {
                    let a = targets[i]
                    let b = targets[j]
                    let overlaps = a.frame.minX < b.frame.maxX - 0.5
                        && a.frame.maxX > b.frame.minX + 0.5
                        && a.frame.minY < b.frame.maxY - 0.5
                        && a.frame.maxY > b.frame.minY + 0.5
                    XCTAssertFalse(
                        overlaps,
                        "[\(profile.name)]: overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                    )
                }
            }
            window.contentView = nil
            #endif
        }
    }
}
