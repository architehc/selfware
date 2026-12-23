import Foundation
@testable import SelfwareSubstrateUI
import XCTest

// MARK: - Native BGTaskScheduler / SADG v1 Sovereign Background Scheduler iOS Test Suite

final class SovereignBackgroundSchedulerTests: XCTestCase {

    // MARK: - 1. Canonical 4 Starter Blueprints, Permitted BGTask Identifiers & Live Graph Bridge

    func testCanonicalFourStarterBlueprintsSchedulePlanningAndOsIdentifiers() throws {
        let starters = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
        XCTAssertEqual(starters.count, 4, "Must mirror all 4 canonical SADG v1 starter blueprints")
        XCTAssertEqual(
            starters.map(\.blueprintId),
            [
                "receipt_ocr_expense_vault",
                "migraine_barometer_alert",
                "morning_sovereign_briefing",
                "percolator_guarded_treasury_watch",
            ]
        )

        // Exact Apple BGTaskSchedulerPermittedIdentifiers and Android WorkManager unique names
        XCTAssertEqual(
            SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers,
            [
                "design.selfware.substrate.heartbeat.refresh",
                "design.selfware.substrate.vault.maintenance",
            ]
        )
        XCTAssertEqual(
            SovereignBackgroundSchedulerTokens.androidUniqueWorkNames,
            [
                "design.selfware.substrate.work.heartbeat.refresh",
                "design.selfware.substrate.work.vault.maintenance",
            ]
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.canonicalBlueprintId(for: "percolator_treasury_watch"),
            "percolator_guarded_treasury_watch"
        )

        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let batch = try scheduler.reconcileAndSubmit(
            blueprints: starters,
            snapshot: .nominalFlagship()
        )

        XCTAssertEqual(batch.plans.count, 4)
        let planById = Dictionary(uniqueKeysWithValues: batch.plans.map { ($0.blueprintId, $0) })

        // 1. Receipt OCR -> Vault Maintenance (BGProcessingTaskRequest)
        let receiptPlan = try XCTUnwrap(planById["receipt_ocr_expense_vault"])
        XCTAssertEqual(receiptPlan.decision, .executed)
        XCTAssertTrue(receiptPlan.canScheduleOsTask)
        XCTAssertEqual(receiptPlan.iosTaskIdentifier, "design.selfware.substrate.vault.maintenance")
        XCTAssertEqual(receiptPlan.iosRequestType, "BGProcessingTaskRequest")
        XCTAssertEqual(receiptPlan.androidUniqueWorkName, "design.selfware.substrate.work.vault.maintenance")

        // 2. Migraine Barometer -> Heartbeat Refresh (BGAppRefreshTaskRequest)
        let baroPlan = try XCTUnwrap(planById["migraine_barometer_alert"])
        XCTAssertEqual(baroPlan.decision, .executed)
        XCTAssertTrue(baroPlan.canScheduleOsTask)
        XCTAssertEqual(baroPlan.iosTaskIdentifier, "design.selfware.substrate.heartbeat.refresh")
        XCTAssertEqual(baroPlan.iosRequestType, "BGAppRefreshTaskRequest")

        // 3. Morning Sovereign Briefing -> Heartbeat Refresh (BGAppRefreshTaskRequest)
        let morningPlan = try XCTUnwrap(planById["morning_sovereign_briefing"])
        XCTAssertEqual(morningPlan.decision, .executed)
        XCTAssertTrue(morningPlan.canScheduleOsTask)
        XCTAssertEqual(morningPlan.iosTaskIdentifier, "design.selfware.substrate.heartbeat.refresh")
        XCTAssertEqual(morningPlan.effectiveRamMb, 1450)
        XCTAssertFalse(morningPlan.downshiftedToFallback)

        // 4. Percolator Treasury L3 -> REFUSED from background scheduling!
        let treasuryPlan = try XCTUnwrap(planById["percolator_guarded_treasury_watch"])
        XCTAssertEqual(treasuryPlan.decision, .blockedBurnableL3)
        XCTAssertFalse(treasuryPlan.canScheduleOsTask)
        XCTAssertFalse(treasuryPlan.shouldExecuteNow)

        // Exactly 2 OS lanes submitted (heartbeat.refresh + vault.maintenance), NEVER containing L3 treasury
        XCTAssertEqual(driver.submittedRequests.count, 2)
        for req in driver.submittedRequests {
            XCTAssertFalse(req.blueprintIds.contains("percolator_guarded_treasury_watch"))
            XCTAssertFalse(req.requiresNetworkConnectivity)
            XCTAssertEqual(req.androidNetworkType, .notRequired)
        }

        // Live AutomationDataflowEngine built-in graphs bridge cleanly into SovereignBackgroundBlueprintSpec
        let liveGraphs = AutomationDataflowEngine.builtInBlueprints()
        XCTAssertEqual(liveGraphs.count, 4)
        let bridgedSpecs = liveGraphs.map { SovereignBackgroundBlueprintSpec.from(graph: $0) }
        XCTAssertEqual(
            Set(bridgedSpecs.map(\.blueprintId)),
            Set(starters.map(\.blueprintId))
        )
        let bridgedTreasury = try XCTUnwrap(
            bridgedSpecs.first(where: { $0.blueprintId == "percolator_guarded_treasury_watch" })
        )
        XCTAssertTrue(bridgedTreasury.requiresForegroundBiometric)
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: bridgedTreasury, snapshot: .nominalFlagship()).decision,
            .blockedBurnableL3
        )
    }

    // MARK: - 2. 0 B Cloud Egress, Network-Not-Required Hard Lock & Airplane Mode

    func testZeroByteOfflineNetworkNotRequiredAirlockAndAirplaneMode() throws {
        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()

        // Airplane Mode MUST succeed cleanly with 0 B cloud egress and requiresNetworkConnectivity == false
        let airplaneSnapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship(airplaneMode: true)
        let batch = try scheduler.reconcileAndSubmit(blueprints: [morning], snapshot: airplaneSnapshot)
        XCTAssertEqual(batch.osRequests.count, 1)
        let submitted = try XCTUnwrap(driver.submittedRequests.first)
        XCTAssertFalse(submitted.requiresNetworkConnectivity)
        XCTAssertEqual(submitted.androidNetworkType, .notRequired)

        let entry = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: airplaneSnapshot,
            policySha256: batch.policySha256,
            nowUnixMs: 1_765_670_400_000
        ) { _, _ in 38 }
        XCTAssertEqual(entry.decision, .executed)
        XCTAssertEqual(entry.cloudEgressBytes, 0)
        XCTAssertEqual(entry.biometricEgressBytes, 0)
        XCTAssertEqual(entry.durationMs, 38)
        XCTAssertTrue(entry.reason.contains("Airplane Mode"))

        // Attempting to submit an OS task with requiresNetworkConnectivity = true MUST fail closed
        let illegalNetReq = SovereignOsTaskRequest(
            taskKind: .heartbeatRefresh,
            iosTaskIdentifier: SovereignBackgroundSchedulerTokens.iosHeartbeatRefreshIdentifier,
            iosRequestType: "BGAppRefreshTaskRequest",
            androidUniqueWorkName: SovereignBackgroundSchedulerTokens.androidHeartbeatRefreshWorkName,
            androidWorkTag: "sadg_v1_heartbeat_refresh",
            androidNetworkType: .connected,
            requiresNetworkConnectivity: true,
            requiresCharging: false,
            requiresBatteryNotLow: true,
            earliestBeginDelaySeconds: 900,
            androidRepeatIntervalMinutes: 15,
            androidFlexIntervalMinutes: 5,
            blueprintIds: ["morning_sovereign_briefing"],
            policySha256: batch.policySha256
        )
        XCTAssertThrowsError(try driver.submit(illegalNetReq)) { error in
            XCTAssertEqual(
                error as? SovereignBackgroundSchedulerError,
                .networkConnectivityForbidden(identifier: SovereignBackgroundSchedulerTokens.iosHeartbeatRefreshIdentifier)
            )
        }

        // Any blueprint requesting network connectivity or non-zero egress is blocked fail-closed
        let netBlueprint = SovereignBackgroundBlueprintSpec(
            blueprintId: "illegal_cloud_sync",
            title: "Illegal Cloud Sync",
            taskKind: .vaultMaintenance,
            triggerKind: .vaultMaintenance,
            heartbeatTriggerKey: "cloud_sync",
            autonomyTier: .l1Draft,
            cooldownSec: 300,
            repeatIntervalMinutes: 30,
            maxRunsPerDay: 4,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 2,
            requestedNetworkType: .connected
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: netBlueprint, snapshot: airplaneSnapshot).decision,
            .blockedCycleOrTaint
        )

        let leakyBlueprint = SovereignBackgroundBlueprintSpec(
            blueprintId: "leaky_egress_flow",
            title: "Leaky Flow",
            taskKind: .vaultMaintenance,
            triggerKind: .vaultMaintenance,
            heartbeatTriggerKey: "leak",
            autonomyTier: .l1Draft,
            cooldownSec: 300,
            repeatIntervalMinutes: 30,
            maxRunsPerDay: 4,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 2,
            cloudEgressBytes: 64
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: leakyBlueprint, snapshot: airplaneSnapshot).decision,
            .blockedCycleOrTaint
        )
    }

    // MARK: - 3. Automatic Battery (< 20% Unplugged) & Thermal (>= 3) Deferral Without Data Loss

    func testLowBatteryAndThermalCriticalDeferralPreservesPendingWorkWithoutDataLoss() throws {
        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
        let policySha = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()

        var executorCalls = 0

        // 1. batteryPct = 19% unplugged -> deferred_low_battery, zero data loss, retry requests charging
        let lowBatteryUnplugged = SovereignBackgroundDeviceSnapshot(
            batteryPct: 19,
            isCharging: false,
            thermalLevel: 0,
            availRamMb: 4096
        )
        let lowBatEntry = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: lowBatteryUnplugged,
            policySha256: policySha,
            nowUnixMs: 1_765_670_401_000
        ) { _, _ in
            executorCalls += 1
            return 25
        }
        XCTAssertEqual(lowBatEntry.decision, .deferredLowBattery)
        XCTAssertEqual(lowBatEntry.durationMs, 0)
        XCTAssertEqual(lowBatEntry.cloudEgressBytes, 0)
        XCTAssertEqual(executorCalls, 0)
        XCTAssertEqual(scheduler.pendingDeferredBlueprintIds, ["morning_sovereign_briefing"])
        let lowBatRetry = try XCTUnwrap(driver.submittedRequests.first)
        XCTAssertTrue(lowBatRetry.requiresCharging)
        XCTAssertFalse(lowBatRetry.requiresNetworkConnectivity)
        XCTAssertEqual(lowBatRetry.earliestBeginDelaySeconds, 1800)

        // 2. batteryPct = 19% PLUGGED IN -> NOT deferred, executes cleanly!
        let lowBatteryCharging = SovereignBackgroundDeviceSnapshot(
            batteryPct: 19,
            isCharging: true,
            thermalLevel: 0,
            availRamMb: 4096
        )
        let chargingEntry = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: lowBatteryCharging,
            policySha256: policySha,
            nowUnixMs: 1_765_670_402_000
        ) { _, _ in
            executorCalls += 1
            return 44
        }
        XCTAssertEqual(chargingEntry.decision, .executed)
        XCTAssertEqual(chargingEntry.durationMs, 44)
        XCTAssertEqual(executorCalls, 1)
        XCTAssertTrue(scheduler.pendingDeferredBlueprintIds.isEmpty, "Recovered wake drains deferred queue without data loss")

        // 3. batteryPct = 20% unplugged -> boundary executes cleanly!
        let bat20Plan = SovereignBackgroundPolicyEngine.evaluatePolicy(
            job: morning,
            snapshot: SovereignBackgroundDeviceSnapshot(batteryPct: 20, isCharging: false, thermalLevel: 0, availRamMb: 4096)
        )
        XCTAssertEqual(bat20Plan.decision, .executed)

        // 4. thermalLevel = 3 (Critical) -> deferred_thermal, zero data loss
        let thermalCritical = SovereignBackgroundDeviceSnapshot(
            batteryPct: 90,
            isCharging: true,
            thermalLevel: 3,
            availRamMb: 4096
        )
        let thermalEntry = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: thermalCritical,
            policySha256: policySha,
            nowUnixMs: 1_765_670_403_000
        ) { _, _ in
            executorCalls += 1
            return 10
        }
        XCTAssertEqual(thermalEntry.decision, .deferredThermal)
        XCTAssertEqual(thermalEntry.durationMs, 0)
        XCTAssertEqual(executorCalls, 1)
        XCTAssertEqual(scheduler.pendingDeferredBlueprintIds, ["morning_sovereign_briefing"])
        let thermalRetry = try XCTUnwrap(driver.submittedRequests.first)
        XCTAssertEqual(thermalRetry.earliestBeginDelaySeconds, 900)
        XCTAssertFalse(thermalRetry.requiresNetworkConnectivity)

        // 5. thermalLevel = 2 (Warm/Serious, < 3) -> runs in ADG2 downshifted fallback mode (320 MB instead of 1450 MB)
        let thermalWarm = SovereignBackgroundDeviceSnapshot(
            batteryPct: 80,
            isCharging: false,
            thermalLevel: 2,
            availRamMb: 4096
        )
        let warmEntry = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: thermalWarm,
            policySha256: policySha,
            nowUnixMs: 1_765_670_404_000
        ) { _, downshifted in
            XCTAssertTrue(downshifted)
            executorCalls += 1
            return 21
        }
        XCTAssertEqual(warmEntry.decision, .executed)
        XCTAssertTrue(warmEntry.downshiftedToFallback)
        XCTAssertEqual(warmEntry.effectiveRamMb, 320)
        XCTAssertEqual(executorCalls, 2)
        XCTAssertTrue(scheduler.pendingDeferredBlueprintIds.isEmpty)
    }

    // MARK: - 4. Strict L3_BURNABLE & L3 Biometric Background Isolation

    func testStrictL3BurnableAndBiometricBackgroundRefusal() throws {
        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let burnable = SovereignBackgroundPolicyEngine.burnableHealthHrLegalSpecimen()
        let treasuryL3 = SovereignBackgroundPolicyEngine.blueprintPercolatorGuardedTreasuryWatch()
        let nominal = SovereignBackgroundDeviceSnapshot.nominalFlagship()

        // Reconciling ONLY L3_BURNABLE + L3_BIOMETRIC_SIGN MUST submit ZERO OS background tasks
        let batch = try scheduler.reconcileAndSubmit(blueprints: [burnable, treasuryL3], snapshot: nominal)
        XCTAssertTrue(batch.osRequests.isEmpty)
        XCTAssertTrue(driver.submittedRequests.isEmpty)
        XCTAssertEqual(
            Set(batch.cancelledIdentifiers),
            Set(SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers)
        )

        var invoked = false
        let burnableReceipt = try scheduler.executeBackgroundWake(
            job: burnable,
            snapshot: nominal,
            policySha256: batch.policySha256,
            nowUnixMs: 1_765_670_500_000
        ) { _, _ in
            invoked = true
            return 99
        }
        XCTAssertEqual(burnableReceipt.decision, .blockedBurnableL3)
        XCTAssertEqual(burnableReceipt.durationMs, 0)
        XCTAssertEqual(burnableReceipt.cloudEgressBytes, 0)
        XCTAssertFalse(invoked, "L3_BURNABLE flow must NEVER invoke background executor")

        let treasuryReceipt = try scheduler.executeBackgroundWake(
            job: treasuryL3,
            snapshot: nominal,
            policySha256: batch.policySha256,
            nowUnixMs: 1_765_670_501_000
        ) { _, _ in
            invoked = true
            return 99
        }
        XCTAssertEqual(treasuryReceipt.decision, .blockedBurnableL3)
        XCTAssertEqual(treasuryReceipt.durationMs, 0)
        XCTAssertEqual(treasuryReceipt.cloudEgressBytes, 0)
        XCTAssertFalse(invoked, "L3_BIOMETRIC_SIGN flow must NEVER invoke background executor")
        XCTAssertTrue(driver.submittedRequests.isEmpty)
    }

    // MARK: - 5. SADG v1 Cycle, Taint-Fence, KV 4-Bit Lock, Cooldown, Depth & Global Kill-Switch

    func testSadgCycleTaintFenceKvLockCooldownDepthAndKillSwitchFailClosed() throws {
        // Standalone Kahn cycle & ADG3 BFS taint-fence verification
        let cyclicTopo = SovereignBackgroundPolicyEngine.validateTopology(
            nodeIds: ["n0", "n1", "n2"],
            edges: [
                SovereignTopologyEdge(src: "n0", dst: "n1"),
                SovereignTopologyEdge(src: "n1", dst: "n2"),
                SovereignTopologyEdge(src: "n2", dst: "n0"),
            ],
            untrustedTriggerIds: [],
            taintFenceIds: [],
            privilegedSinkIds: []
        )
        XCTAssertTrue(cyclicTopo.hasCycle)
        XCTAssertFalse(cyclicTopo.isValid)

        let unfencedTopo = SovereignBackgroundPolicyEngine.validateTopology(
            nodeIds: ["ocr", "etl", "vault"],
            edges: [
                SovereignTopologyEdge(src: "ocr", dst: "etl"),
                SovereignTopologyEdge(src: "etl", dst: "vault"),
            ],
            untrustedTriggerIds: ["ocr"],
            taintFenceIds: [],
            privilegedSinkIds: ["vault"]
        )
        XCTAssertFalse(unfencedTopo.hasCycle)
        XCTAssertTrue(unfencedTopo.hasUnfencedUntrustedPath)
        XCTAssertFalse(unfencedTopo.isValid)

        let fencedTopo = SovereignBackgroundPolicyEngine.validateTopology(
            nodeIds: ["ocr", "fence", "etl", "vault"],
            edges: [
                SovereignTopologyEdge(src: "ocr", dst: "fence"),
                SovereignTopologyEdge(src: "fence", dst: "etl"),
                SovereignTopologyEdge(src: "etl", dst: "vault"),
            ],
            untrustedTriggerIds: ["ocr"],
            taintFenceIds: ["fence"],
            privilegedSinkIds: ["vault"]
        )
        XCTAssertTrue(fencedTopo.isValid)
        XCTAssertEqual(fencedTopo.maxHopDepth, 3)

        let nominal = SovereignBackgroundDeviceSnapshot.nominalFlagship()

        // Cycle, unfenced taint, depth > 8, cooldown < 60, and forbidden KV (q8_0/f16/f32) -> blocked_cycle_or_taint
        let cyclicJob = SovereignBackgroundBlueprintSpec(
            blueprintId: "cyclic_flow",
            title: "Cyclic Flow",
            taskKind: .heartbeatRefresh,
            triggerKind: .timeCron,
            heartbeatTriggerKey: "cyclic",
            autonomyTier: .l1Draft,
            cooldownSec: 60,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 4,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 2,
            hasCycle: true
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: cyclicJob, snapshot: nominal).decision,
            .blockedCycleOrTaint
        )

        let unfencedJob = SovereignBackgroundBlueprintSpec(
            blueprintId: "unfenced_ocr",
            title: "Unfenced OCR",
            taskKind: .vaultMaintenance,
            triggerKind: .dataChange,
            heartbeatTriggerKey: "ocr",
            autonomyTier: .l2LocalSafeAct,
            cooldownSec: 60,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 4,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 2,
            hasUntrustedTrigger: true,
            hasTaintFence: false,
            hasPrivilegedSink: true
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: unfencedJob, snapshot: nominal).decision,
            .blockedCycleOrTaint
        )

        let deepJob = SovereignBackgroundBlueprintSpec(
            blueprintId: "too_deep",
            title: "Too Deep",
            taskKind: .heartbeatRefresh,
            triggerKind: .timeCron,
            heartbeatTriggerKey: "deep",
            autonomyTier: .l1Draft,
            cooldownSec: 60,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 4,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 9
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: deepJob, snapshot: nominal).decision,
            .blockedCycleOrTaint
        )

        let fastJob = SovereignBackgroundBlueprintSpec(
            blueprintId: "fast_cooldown",
            title: "Fast Cooldown",
            taskKind: .heartbeatRefresh,
            triggerKind: .timeCron,
            heartbeatTriggerKey: "fast",
            autonomyTier: .l1Draft,
            cooldownSec: 59,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 4,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 2
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(job: fastJob, snapshot: nominal).decision,
            .blockedCycleOrTaint
        )

        for forbiddenKv in [SovereignBackgroundKvPolicy.q8_0, .f16, .f32] {
            let badKvJob = SovereignBackgroundBlueprintSpec(
                blueprintId: "bad_kv_\(forbiddenKv.rawValue)",
                title: "Bad KV",
                taskKind: .heartbeatRefresh,
                triggerKind: .timeCron,
                heartbeatTriggerKey: "bad_kv",
                autonomyTier: .l1Draft,
                cooldownSec: 60,
                repeatIntervalMinutes: 15,
                maxRunsPerDay: 4,
                peakRamMb: 320,
                fallbackRamMb: 0,
                kvPolicy: forbiddenKv,
                hopDepth: 2
            )
            XCTAssertEqual(
                SovereignBackgroundPolicyEngine.evaluatePolicy(job: badKvJob, snapshot: nominal).decision,
                .blockedCycleOrTaint
            )
        }

        // ADG2: Missing hardware barometer on iPad blocks migraine_barometer_alert honestly
        let ipadNoBaro = SovereignBackgroundDeviceSnapshot(
            batteryPct: 90,
            isCharging: true,
            thermalLevel: 0,
            availRamMb: 6144,
            hasBarometerSensor: false
        )
        XCTAssertEqual(
            SovereignBackgroundPolicyEngine.evaluatePolicy(
                job: SovereignBackgroundPolicyEngine.blueprintMigraineBarometerAlert(),
                snapshot: ipadNoBaro
            ).decision,
            .blockedMissingRequirement
        )

        // ADG5: Global Kill-Switch cancels ALL scheduled OS tasks unconditionally
        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let starters = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
        _ = try scheduler.reconcileAndSubmit(blueprints: starters, snapshot: nominal)
        XCTAssertEqual(driver.submittedRequests.count, 2)

        let killSnapshot = SovereignBackgroundDeviceSnapshot(globalKillSwitch: true)
        let killedBatch = try scheduler.reconcileAndSubmit(blueprints: starters, snapshot: killSnapshot)
        XCTAssertTrue(killedBatch.plans.allSatisfy { $0.decision == .blockedKillSwitch })
        XCTAssertTrue(driver.submittedRequests.isEmpty)
        XCTAssertEqual(driver.cancelAllInvocations, 1)
    }

    // MARK: - 6. Deterministic Append-Only RUN_LEDGER.jsonl & Zero-Egress Enforcement

    func testRunLedgerDeterministicAppendMonotonicityZeroEgressAndJsonlFormat() throws {
        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let policySha = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()

        let morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
        let receipt = SovereignBackgroundPolicyEngine.blueprintReceiptOcrExpenseVault()
        let burnable = SovereignBackgroundPolicyEngine.burnableHealthHrLegalSpecimen()
        let unfenced = SovereignBackgroundBlueprintSpec(
            blueprintId: "unfenced_ocr_taint",
            title: "Unfenced OCR Taint",
            taskKind: .vaultMaintenance,
            triggerKind: .dataChange,
            heartbeatTriggerKey: "ocr_raw",
            autonomyTier: .l2LocalSafeAct,
            cooldownSec: 60,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 12,
            peakRamMb: 0,
            fallbackRamMb: 0,
            hopDepth: 2,
            hasUntrustedTrigger: true,
            hasTaintFence: false,
            hasPrivilegedSink: true
        )

        // Record all 5 required decision types in deterministic sequence
        let e1 = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: .nominalFlagship(airplaneMode: true),
            policySha256: policySha,
            nowUnixMs: 1_765_670_400_000
        ) { _, _ in 42 }
        let e2 = try scheduler.executeBackgroundWake(
            job: receipt,
            snapshot: SovereignBackgroundDeviceSnapshot(batteryPct: 14, isCharging: false, thermalLevel: 0, availRamMb: 4096),
            policySha256: policySha,
            nowUnixMs: 1_765_670_460_000
        )
        let e3 = try scheduler.executeBackgroundWake(
            job: morning,
            snapshot: SovereignBackgroundDeviceSnapshot(batteryPct: 85, isCharging: true, thermalLevel: 3, availRamMb: 4096),
            policySha256: policySha,
            nowUnixMs: 1_765_670_520_000
        )
        let e4 = try scheduler.executeBackgroundWake(
            job: burnable,
            snapshot: .nominalFlagship(),
            policySha256: policySha,
            nowUnixMs: 1_765_670_580_000
        )
        let e5 = try scheduler.executeBackgroundWake(
            job: unfenced,
            snapshot: .nominalFlagship(),
            policySha256: policySha,
            nowUnixMs: 1_765_670_640_000
        )

        XCTAssertEqual([e1.decision, e2.decision, e3.decision, e4.decision, e5.decision], [
            .executed,
            .deferredLowBattery,
            .deferredThermal,
            .blockedBurnableL3,
            .blockedCycleOrTaint,
        ])
        XCTAssertEqual(scheduler.ledger.count, 5)
        XCTAssertEqual(e1.runId, "run_000001_morning_sovereign_briefing")
        XCTAssertEqual(e5.runId, "run_000005_unfenced_ocr_taint")

        let jsonl = scheduler.ledger.exportJsonl()
        let lines = jsonl.split(separator: "\n", omittingEmptySubsequences: true)
        XCTAssertEqual(lines.count, 5)
        for line in lines {
            let data = try XCTUnwrap(String(line).data(using: .utf8))
            let obj = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
            XCTAssertEqual(obj["cloudEgressBytes"] as? Int, 0)
            XCTAssertEqual(obj["biometricEgressBytes"] as? Int, 0)
            XCTAssertNotNil(obj["runId"] as? String)
            XCTAssertNotNil(obj["blueprintId"] as? String)
            XCTAssertNotNil(obj["triggerKind"] as? String)
            XCTAssertNotNil(obj["decision"] as? String)
            XCTAssertNotNil(obj["durationMs"] as? Int)
        }

        // Fail-closed guards on SovereignRunLedger.append
        let badEgress = SovereignRunLedgerEntry(
            seqNo: 6,
            runId: "run_000006_bad",
            blueprintId: "morning_sovereign_briefing",
            triggerKind: .timeCron,
            decision: .executed,
            durationMs: 10,
            cloudEgressBytes: 1,
            biometricEgressBytes: 0,
            timestampUnixMs: 1_765_670_700_000,
            policySha256: policySha,
            downshiftedToFallback: false,
            effectiveRamMb: 320,
            reason: "tampered"
        )
        XCTAssertThrowsError(try scheduler.ledger.append(badEgress)) { err in
            XCTAssertEqual(
                err as? SovereignBackgroundSchedulerError,
                .nonZeroEgressViolation(location: "run_ledger:run_000006_bad", cloudBytes: 1, biometricBytes: 0)
            )
        }

        let badSeq = SovereignRunLedgerEntry(
            seqNo: 99,
            runId: "run_000099_bad",
            blueprintId: "morning_sovereign_briefing",
            triggerKind: .timeCron,
            decision: .executed,
            durationMs: 10,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            timestampUnixMs: 1_765_670_700_000,
            policySha256: policySha,
            downshiftedToFallback: false,
            effectiveRamMb: 320,
            reason: "out of order"
        )
        XCTAssertThrowsError(try scheduler.ledger.append(badSeq)) { err in
            XCTAssertEqual(
                err as? SovereignBackgroundSchedulerError,
                .nonMonotonicLedgerSequence(expected: 6, actual: 99)
            )
        }
        XCTAssertEqual(scheduler.ledger.count, 5, "Rejected entries must not mutate append-only ledger")
        // Bit-exact cross-platform RUN_LEDGER.jsonl SHA-256 matching Android SovereignBackgroundSchedulerUnitTest
        XCTAssertEqual(
            scheduler.ledger.ledgerSha256Hex(),
            "e7c2aec409b3d096cf64d8cd0713b8699d5a72aa4b4fb91aee539539a5a25f35"
        )
    }

    // MARK: - 7. Bit-Exact Cross-Platform SHA-256 Schedule Policy Hash Parity

    func testBitExactCrossPlatformSchedulePolicySha256Parity() {
        let expectedCrossPlatformPolicySha256 =
            "76d1161190414570d019b0c1a79e43684144baecb3b1d4bc84cfe98e117410fc"
        let starters = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
        let forwardHash = SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(blueprints: starters)
        let reversedHash = SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(blueprints: starters.reversed())
        let canonicalHash = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()

        XCTAssertEqual(forwardHash.count, 64)
        XCTAssertEqual(forwardHash, reversedHash, "Policy SHA-256 must be order-independent")
        XCTAssertEqual(forwardHash, canonicalHash)
        XCTAssertEqual(
            canonicalHash,
            expectedCrossPlatformPolicySha256,
            "iOS Schedule Policy SHA-256 must match Android Kotlin bit-for-bit"
        )

        // Mutating any single blueprint property MUST change the policy SHA-256
        let withBurnable = starters + [SovereignBackgroundPolicyEngine.burnableHealthHrLegalSpecimen()]
        let mutatedHash = SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(blueprints: withBurnable)
        XCTAssertNotEqual(forwardHash, mutatedHash)
    }

    // MARK: - 8. Permitted Identifier Registration, Simulated OS Wake & Redacted Logging

    private final class LockedStringBuffer: @unchecked Sendable {
        private let lock = NSLock()
        private var items: [String] = []

        func append(_ item: String) {
            lock.lock()
            items.append(item)
            lock.unlock()
        }

        func snapshot() -> [String] {
            lock.lock()
            defer { lock.unlock() }
            return items
        }
    }

    func testDriverRegistrationLifecycleAndSimulatedOsWake() {
        let driver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: driver)
        let wokenIds = LockedStringBuffer()

        let registered = scheduler.registerPermittedTasks { ctx in
            wokenIds.append(ctx.identifier)
            ctx.markCompleted(true)
        }
        XCTAssertTrue(registered)
        XCTAssertEqual(
            driver.registeredIdentifiers,
            [
                "design.selfware.substrate.heartbeat.refresh",
                "design.selfware.substrate.vault.maintenance",
            ]
        )

        // Unpermitted identifier registration MUST fail closed
        XCTAssertFalse(driver.register(identifier: "com.evil.cloud.telemetry") { $0.markCompleted(false) })

        // Simulated OS wake dispatches cleanly
        XCTAssertTrue(driver.simulateOsWake(identifier: "design.selfware.substrate.heartbeat.refresh"))
        XCTAssertTrue(driver.simulateOsWake(identifier: "design.selfware.substrate.vault.maintenance"))
        XCTAssertEqual(
            wokenIds.snapshot(),
            [
                "design.selfware.substrate.heartbeat.refresh",
                "design.selfware.substrate.vault.maintenance",
            ]
        )

        // Redacted description hides vault payload markers
        let desc = SovereignBackgroundPolicyEngine.blueprintReceiptOcrExpenseVault().description
        XCTAssertTrue(desc.contains("[REDACTED_VAULT_DATA]"))
    }

    func testIO3HonestOsSchedulerReceiptNeverClaimsArmedOrExecutedWithoutOsRegistration() throws {
        let inMemDriver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: inMemDriver)
        _ = scheduler.registerPermittedTasks { $0.markCompleted(true) }
        _ = try scheduler.reconcileAndSubmit(
            blueprints: SovereignBackgroundPolicyEngine.canonicalStarterBlueprints(),
            snapshot: .nominalFlagship()
        )
        _ = try scheduler.executeBackgroundWake(
            job: SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing(),
            snapshot: .nominalFlagship(),
            nowUnixMs: 1_765_670_800_000
        )

        let receipt = scheduler.currentOsRegistrationReceipt
        XCTAssertFalse(receipt.isOsRegistered)
        XCTAssertFalse(receipt.hasSubmittedOsJob)
        XCTAssertFalse(receipt.hasExecutedOsWake)
        XCTAssertEqual(
            receipt.honestStatusLabel,
            "Manual / Foreground Only (OS background scheduler not registered)"
        )

        var studioState = AutomationDataflowStudioState.sampleDeterministicState()
        studioState.toggleGlobalKillSwitch()
        studioState.toggleGlobalKillSwitch()
        XCTAssertTrue(
            studioState.statusBanner.contains("Manual / Foreground Only (OS background scheduler not registered)")
        )
        XCTAssertFalse(studioState.statusBanner.contains("armed locally"))
    }

    func testLiveDeviceProbeReflectsProcessInfoThermalLowPowerAndConservativeFallbacks() throws {
        let live = SovereignBackgroundDeviceSnapshot.probeLiveDevice()
        let expectedThermal = SovereignBackgroundDeviceSnapshot.mapThermalState(ProcessInfo.processInfo.thermalState)
        XCTAssertEqual(live.thermalLevel, expectedThermal)
        if #available(macOS 12.0, iOS 11.0, *) {
            XCTAssertEqual(live.isLowPowerModeEnabled, ProcessInfo.processInfo.isLowPowerModeEnabled)
        }
        // Live probe MUST NOT fabricate static flagship 4096/8192 MiB or 82%/92% battery when unmeasured!
        if !live.ramHeadroomMeasured {
            XCTAssertLessThanOrEqual(live.availRamMb, 1024)
            XCTAssertNotEqual(live.availRamMb, 4096)
            XCTAssertNotEqual(live.availRamMb, 8192)
        }
        if !live.batteryMeasured {
            XCTAssertLessThanOrEqual(live.batteryPct, SovereignBackgroundSchedulerTokens.lowBatteryDeferralPct)
            XCTAssertNotEqual(live.batteryPct, 82)
            XCTAssertNotEqual(live.batteryPct, 92)
        }

        // Verify deterministic thermal mapping, Low Power Mode downshift, Jetsam vs conservative physical-RAM fallback,
        // and `< 0` unknown UIDevice.batteryLevel (`-1.0`) handling (`Imp-2`).
        let unknownBatLowPower = SovereignBackgroundDeviceSnapshot.fromHostTelemetry(
            thermalState: .serious,
            isLowPowerModeEnabled: true,
            jetsamAvailableBytes: nil,
            physicalMemoryBytes: 16 * 1024 * 1024 * 1024,
            rawBatteryLevel: -1.0,
            isCharging: false,
            hasBarometerSensor: false,
            hasCameraSensor: true,
            hasSecureEnclave: false
        )
        XCTAssertEqual(unknownBatLowPower.thermalLevel, 2)
        XCTAssertTrue(unknownBatLowPower.isLowPowerModeEnabled)
        XCTAssertFalse(unknownBatLowPower.ramHeadroomMeasured)
        XCTAssertEqual(unknownBatLowPower.availRamMb, 1024)
        XCTAssertFalse(unknownBatLowPower.batteryMeasured)
        XCTAssertEqual(unknownBatLowPower.batteryPct, SovereignBackgroundSchedulerTokens.lowBatteryDownshiftPct)

        let measuredJetsamCritical = SovereignBackgroundDeviceSnapshot.fromHostTelemetry(
            thermalState: .critical,
            isLowPowerModeEnabled: false,
            jetsamAvailableBytes: 2400 * 1024 * 1024,
            physicalMemoryBytes: 8 * 1024 * 1024 * 1024,
            rawBatteryLevel: 0.64,
            isCharging: true,
            hasBarometerSensor: true,
            hasCameraSensor: true,
            hasSecureEnclave: true
        )
        XCTAssertEqual(measuredJetsamCritical.thermalLevel, 3)
        XCTAssertTrue(measuredJetsamCritical.ramHeadroomMeasured)
        XCTAssertEqual(measuredJetsamCritical.availRamMb, 2400)
        XCTAssertTrue(measuredJetsamCritical.batteryMeasured)
        XCTAssertEqual(measuredJetsamCritical.batteryPct, 64)
        XCTAssertTrue(measuredJetsamCritical.isCharging)
    }
}
