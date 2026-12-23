package design.selfware.substrate

import design.selfware.substrate.bridge.InMemoryWorkManagerDriver
import design.selfware.substrate.bridge.SovereignBackgroundAutonomyTier
import design.selfware.substrate.bridge.SovereignBackgroundBlueprintSpec
import design.selfware.substrate.bridge.SovereignBackgroundDeviceSnapshot
import design.selfware.substrate.bridge.SovereignBackgroundKvPolicy
import design.selfware.substrate.bridge.SovereignBackgroundPolicyEngine
import design.selfware.substrate.bridge.SovereignBackgroundScheduler
import design.selfware.substrate.bridge.SovereignBackgroundSchedulerException
import design.selfware.substrate.bridge.SovereignBackgroundSchedulerTokens
import design.selfware.substrate.bridge.SovereignBackgroundTaskKind
import design.selfware.substrate.bridge.SovereignBackgroundTriggerKind
import design.selfware.substrate.bridge.SovereignNetworkType
import design.selfware.substrate.bridge.SovereignPeriodicWorkRequestSpec
import design.selfware.substrate.bridge.SovereignRunLedgerEntry
import design.selfware.substrate.bridge.SovereignScheduleDecision
import design.selfware.substrate.bridge.SovereignTopologyEdge
import design.selfware.substrate.bridge.SovereignWorkConstraints
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * JVM unit test suite mirroring iOS `SovereignBackgroundSchedulerTests.swift` 1:1 to verify
 * bit-exact cross-platform parity for permanent `SADG v1` (`ADG1`–`ADG5`) background scheduling:
 * 1. All 4 canonical starter blueprints & exact OS WorkManager / BGTaskScheduler identifiers.
 * 2. Hard `NetworkType.NOT_REQUIRED` (`requiresNetworkConnectivity = false`) & Airplane Mode lock.
 * 3. Low-battery (`< 20%` unplugged) & thermal critical (`>= 3`) deferral with zero data loss.
 * 4. Strict `L3_BURNABLE` & `L3_BIOMETRIC_SIGN` refusal from unattended background execution.
 * 5. `SADG v1` Kahn cycle detection, taint-fence closure, 4-bit KV lock, cooldown/depth, and kill-switch.
 * 6. Append-only deterministic `RUN_LEDGER.jsonl` receipts (`cloudEgressBytes == 0`).
 * 7. Bit-exact cross-platform SHA-256 Schedule Policy Hash & Ledger Hash matching iOS Swift.
 * 8. WorkManager `PeriodicWorkRequest` constraints, cancellation lifecycle, and redacted `toString()`.
 */
class SovereignBackgroundSchedulerUnitTest {

    @Test
    fun canonicalFourStarterBlueprintsSchedulePlanningAndOsIdentifiers() {
        val starters = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
        assertEquals(4, starters.size)
        assertEquals(
            listOf(
                "receipt_ocr_expense_vault",
                "migraine_barometer_alert",
                "morning_sovereign_briefing",
                "percolator_guarded_treasury_watch"
            ),
            starters.map { it.blueprintId }
        )

        assertEquals(
            listOf(
                "design.selfware.substrate.heartbeat.refresh",
                "design.selfware.substrate.vault.maintenance"
            ),
            SovereignBackgroundSchedulerTokens.IOS_PERMITTED_IDENTIFIERS
        )
        assertEquals(
            listOf(
                "design.selfware.substrate.work.heartbeat.refresh",
                "design.selfware.substrate.work.vault.maintenance"
            ),
            SovereignBackgroundSchedulerTokens.ANDROID_UNIQUE_WORK_NAMES
        )
        assertEquals(
            "percolator_guarded_treasury_watch",
            SovereignBackgroundPolicyEngine.canonicalBlueprintId("percolator_treasury_watch")
        )

        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val batch = scheduler.reconcileAndEnqueue(
            blueprints = starters,
            snapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship()
        )

        assertEquals(4, batch.plans.size)
        val planById = batch.plans.associateBy { it.blueprintId }

        val receiptPlan = planById.getValue("receipt_ocr_expense_vault")
        assertEquals(SovereignScheduleDecision.EXECUTED, receiptPlan.decision)
        assertTrue(receiptPlan.canScheduleOsTask)
        assertEquals("design.selfware.substrate.work.vault.maintenance", receiptPlan.androidUniqueWorkName)
        assertEquals("design.selfware.substrate.vault.maintenance", receiptPlan.iosTaskIdentifier)
        assertEquals(SovereignNetworkType.NOT_REQUIRED, receiptPlan.androidNetworkType)

        val baroPlan = planById.getValue("migraine_barometer_alert")
        assertEquals(SovereignScheduleDecision.EXECUTED, baroPlan.decision)
        assertTrue(baroPlan.canScheduleOsTask)
        assertEquals("design.selfware.substrate.work.heartbeat.refresh", baroPlan.androidUniqueWorkName)

        val morningPlan = planById.getValue("morning_sovereign_briefing")
        assertEquals(SovereignScheduleDecision.EXECUTED, morningPlan.decision)
        assertTrue(morningPlan.canScheduleOsTask)
        assertEquals("design.selfware.substrate.work.heartbeat.refresh", morningPlan.androidUniqueWorkName)
        assertEquals(1450, morningPlan.effectiveRamMb)
        assertFalse(morningPlan.downshiftedToFallback)

        val treasuryPlan = planById.getValue("percolator_guarded_treasury_watch")
        assertEquals(SovereignScheduleDecision.BLOCKED_BURNABLE_L3, treasuryPlan.decision)
        assertFalse(treasuryPlan.canScheduleOsTask)
        assertFalse(treasuryPlan.shouldExecuteNow)

        val enqueued = driver.enqueuedSpecs()
        assertEquals(2, enqueued.size)
        for (spec in enqueued) {
            assertFalse("L3 treasury must never be enqueued", "percolator_guarded_treasury_watch" in spec.blueprintIds)
            assertEquals(SovereignNetworkType.NOT_REQUIRED, spec.constraints.requiredNetworkType)
            assertFalse(spec.requiresNetworkConnectivity)
            assertTrue(spec.repeatIntervalMinutes >= 15L)
            assertTrue(spec.flexIntervalMinutes >= 5L)
        }
    }

    @Test
    fun zeroByteOfflineNetworkNotRequiredAirlockAndAirplaneMode() {
        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()

        // Airplane Mode MUST succeed cleanly with NetworkType.NOT_REQUIRED and 0 B cloud egress
        val airplaneSnapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship(airplaneMode = true)
        val batch = scheduler.reconcileAndEnqueue(listOf(morning), airplaneSnapshot)
        assertEquals(1, batch.workRequests.size)
        val enqueued = driver.enqueuedSpecs().single()
        assertEquals(SovereignNetworkType.NOT_REQUIRED, enqueued.constraints.requiredNetworkType)
        assertFalse(enqueued.requiresNetworkConnectivity)

        val entry = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = airplaneSnapshot,
            policySha256 = batch.policySha256,
            nowUnixMs = 1_765_670_400_000L
        ) { _, _ -> 38 }
        assertEquals(SovereignScheduleDecision.EXECUTED, entry.decision)
        assertEquals(0, entry.cloudEgressBytes)
        assertEquals(0, entry.biometricEgressBytes)
        assertEquals(38, entry.durationMs)
        assertTrue(entry.reason.contains("Airplane Mode"))

        // Enqueuing a WorkManager spec with NetworkType.CONNECTED MUST throw fail-closed
        val illegalSpec = enqueued.copy(
            constraints = SovereignWorkConstraints(
                requiredNetworkType = SovereignNetworkType.CONNECTED,
                requiresBatteryNotLow = true
            )
        )
        try {
            driver.enqueueUniquePeriodicWork(illegalSpec)
            fail("Expected NetworkConnectivityForbidden when NetworkType.CONNECTED is requested")
        } catch (expected: SovereignBackgroundSchedulerException.NetworkConnectivityForbidden) {
            assertEquals(SovereignBackgroundSchedulerTokens.ANDROID_HEARTBEAT_REFRESH_WORK_NAME, expected.workName)
        }

        // Any blueprint requesting CONNECTED network or non-zero egress is blocked fail-closed
        val netBlueprint = SovereignBackgroundBlueprintSpec(
            blueprintId = "illegal_cloud_sync",
            title = "Illegal Cloud Sync",
            taskKind = SovereignBackgroundTaskKind.VAULT_MAINTENANCE,
            triggerKind = SovereignBackgroundTriggerKind.VAULT_MAINTENANCE,
            heartbeatTriggerKey = "cloud_sync",
            autonomyTier = SovereignBackgroundAutonomyTier.L1_DRAFT,
            cooldownSec = 300,
            repeatIntervalMinutes = 30,
            maxRunsPerDay = 4,
            peakRamMb = 0,
            fallbackRamMb = 0,
            hopDepth = 2,
            requestedNetworkType = SovereignNetworkType.CONNECTED
        )
        assertEquals(
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(netBlueprint, airplaneSnapshot).decision
        )

        val leakyBlueprint = netBlueprint.copy(
            blueprintId = "leaky_egress_flow",
            requestedNetworkType = SovereignNetworkType.NOT_REQUIRED,
            cloudEgressBytes = 64
        )
        assertEquals(
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(leakyBlueprint, airplaneSnapshot).decision
        )
    }

    @Test
    fun lowBatteryAndThermalCriticalDeferralPreservesPendingWorkWithoutDataLoss() {
        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
        val policySha = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()

        var executorCalls = 0

        // 1. batteryPct = 19% unplugged -> deferred_low_battery, zero data loss, retry requests charging
        val lowBatteryUnplugged = SovereignBackgroundDeviceSnapshot(
            batteryPct = 19,
            isCharging = false,
            thermalLevel = 0,
            availRamMb = 4096
        )
        val lowBatEntry = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = lowBatteryUnplugged,
            policySha256 = policySha,
            nowUnixMs = 1_765_670_401_000L
        ) { _, _ ->
            executorCalls += 1
            25
        }
        assertEquals(SovereignScheduleDecision.DEFERRED_LOW_BATTERY, lowBatEntry.decision)
        assertEquals(0, lowBatEntry.durationMs)
        assertEquals(0, lowBatEntry.cloudEgressBytes)
        assertEquals(0, executorCalls)
        assertEquals(listOf("morning_sovereign_briefing"), scheduler.pendingDeferredBlueprintIds)
        val lowBatRetry = driver.enqueuedSpecs().single()
        assertTrue(lowBatRetry.constraints.requiresCharging)
        assertEquals(SovereignNetworkType.NOT_REQUIRED, lowBatRetry.constraints.requiredNetworkType)
        assertEquals(1800L, lowBatRetry.initialDelaySeconds)

        // 2. batteryPct = 19% charging -> NOT deferred, executes cleanly!
        val lowBatteryCharging = SovereignBackgroundDeviceSnapshot(
            batteryPct = 19,
            isCharging = true,
            thermalLevel = 0,
            availRamMb = 4096
        )
        val chargingEntry = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = lowBatteryCharging,
            policySha256 = policySha,
            nowUnixMs = 1_765_670_402_000L
        ) { _, _ ->
            executorCalls += 1
            44
        }
        assertEquals(SovereignScheduleDecision.EXECUTED, chargingEntry.decision)
        assertEquals(44, chargingEntry.durationMs)
        assertEquals(1, executorCalls)
        assertTrue(scheduler.pendingDeferredBlueprintIds.isEmpty())

        // 3. batteryPct = 20% unplugged -> boundary executes cleanly!
        val bat20Plan = SovereignBackgroundPolicyEngine.evaluatePolicy(
            morning,
            SovereignBackgroundDeviceSnapshot(batteryPct = 20, isCharging = false, thermalLevel = 0, availRamMb = 4096)
        )
        assertEquals(SovereignScheduleDecision.EXECUTED, bat20Plan.decision)

        // 4. thermalLevel = 3 (Critical) -> deferred_thermal, zero data loss
        val thermalCritical = SovereignBackgroundDeviceSnapshot(
            batteryPct = 90,
            isCharging = true,
            thermalLevel = 3,
            availRamMb = 4096
        )
        val thermalEntry = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = thermalCritical,
            policySha256 = policySha,
            nowUnixMs = 1_765_670_403_000L
        ) { _, _ ->
            executorCalls += 1
            10
        }
        assertEquals(SovereignScheduleDecision.DEFERRED_THERMAL, thermalEntry.decision)
        assertEquals(0, thermalEntry.durationMs)
        assertEquals(1, executorCalls)
        assertEquals(listOf("morning_sovereign_briefing"), scheduler.pendingDeferredBlueprintIds)
        val thermalRetry = driver.enqueuedSpecs().single()
        assertEquals(900L, thermalRetry.initialDelaySeconds)
        assertEquals(SovereignNetworkType.NOT_REQUIRED, thermalRetry.constraints.requiredNetworkType)

        // 5. thermalLevel = 2 (Warm, < 3) -> runs in ADG2 downshifted fallback mode (320 MB instead of 1450 MB)
        val thermalWarm = SovereignBackgroundDeviceSnapshot(
            batteryPct = 80,
            isCharging = false,
            thermalLevel = 2,
            availRamMb = 4096
        )
        val warmEntry = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = thermalWarm,
            policySha256 = policySha,
            nowUnixMs = 1_765_670_404_000L
        ) { _, downshifted ->
            assertTrue(downshifted)
            executorCalls += 1
            21
        }
        assertEquals(SovereignScheduleDecision.EXECUTED, warmEntry.decision)
        assertTrue(warmEntry.downshiftedToFallback)
        assertEquals(320, warmEntry.effectiveRamMb)
        assertEquals(2, executorCalls)
        assertTrue(scheduler.pendingDeferredBlueprintIds.isEmpty())
    }

    @Test
    fun strictL3BurnableAndBiometricBackgroundRefusal() {
        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val burnable = SovereignBackgroundPolicyEngine.burnableHealthHrLegalSpecimen()
        val treasuryL3 = SovereignBackgroundPolicyEngine.blueprintPercolatorGuardedTreasuryWatch()
        val nominal = SovereignBackgroundDeviceSnapshot.nominalFlagship()

        val batch = scheduler.reconcileAndEnqueue(listOf(burnable, treasuryL3), nominal)
        assertTrue(batch.workRequests.isEmpty())
        assertTrue(driver.enqueuedSpecs().isEmpty())
        assertEquals(
            SovereignBackgroundSchedulerTokens.ANDROID_UNIQUE_WORK_NAMES.toSet(),
            batch.cancelledWorkNames.toSet()
        )

        var invoked = false
        val burnableReceipt = scheduler.executeBackgroundWake(
            job = burnable,
            snapshot = nominal,
            policySha256 = batch.policySha256,
            nowUnixMs = 1_765_670_500_000L
        ) { _, _ ->
            invoked = true
            99
        }
        assertEquals(SovereignScheduleDecision.BLOCKED_BURNABLE_L3, burnableReceipt.decision)
        assertEquals(0, burnableReceipt.durationMs)
        assertEquals(0, burnableReceipt.cloudEgressBytes)
        assertFalse("L3_BURNABLE flow must NEVER invoke background executor", invoked)

        val treasuryReceipt = scheduler.executeBackgroundWake(
            job = treasuryL3,
            snapshot = nominal,
            policySha256 = batch.policySha256,
            nowUnixMs = 1_765_670_501_000L
        ) { _, _ ->
            invoked = true
            99
        }
        assertEquals(SovereignScheduleDecision.BLOCKED_BURNABLE_L3, treasuryReceipt.decision)
        assertEquals(0, treasuryReceipt.durationMs)
        assertEquals(0, treasuryReceipt.cloudEgressBytes)
        assertFalse("L3_BIOMETRIC_SIGN flow must NEVER invoke background executor", invoked)
        assertTrue(driver.enqueuedSpecs().isEmpty())
    }

    @Test
    fun sadgCycleTaintFenceKvLockCooldownDepthAndKillSwitchFailClosed() {
        val cyclicTopo = SovereignBackgroundPolicyEngine.validateTopology(
            nodeIds = listOf("n0", "n1", "n2"),
            edges = listOf(
                SovereignTopologyEdge("n0", "n1"),
                SovereignTopologyEdge("n1", "n2"),
                SovereignTopologyEdge("n2", "n0")
            ),
            untrustedTriggerIds = emptySet(),
            taintFenceIds = emptySet(),
            privilegedSinkIds = emptySet()
        )
        assertTrue(cyclicTopo.hasCycle)
        assertFalse(cyclicTopo.isValid)

        val unfencedTopo = SovereignBackgroundPolicyEngine.validateTopology(
            nodeIds = listOf("ocr", "etl", "vault"),
            edges = listOf(
                SovereignTopologyEdge("ocr", "etl"),
                SovereignTopologyEdge("etl", "vault")
            ),
            untrustedTriggerIds = setOf("ocr"),
            taintFenceIds = emptySet(),
            privilegedSinkIds = setOf("vault")
        )
        assertFalse(unfencedTopo.hasCycle)
        assertTrue(unfencedTopo.hasUnfencedUntrustedPath)
        assertFalse(unfencedTopo.isValid)

        val fencedTopo = SovereignBackgroundPolicyEngine.validateTopology(
            nodeIds = listOf("ocr", "fence", "etl", "vault"),
            edges = listOf(
                SovereignTopologyEdge("ocr", "fence"),
                SovereignTopologyEdge("fence", "etl"),
                SovereignTopologyEdge("etl", "vault")
            ),
            untrustedTriggerIds = setOf("ocr"),
            taintFenceIds = setOf("fence"),
            privilegedSinkIds = setOf("vault")
        )
        assertTrue(fencedTopo.isValid)
        assertEquals(3, fencedTopo.maxHopDepth)

        val nominal = SovereignBackgroundDeviceSnapshot.nominalFlagship()
        val base = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()

        assertEquals(
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(base.copy(hasCycle = true), nominal).decision
        )
        assertEquals(
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(
                base.copy(hasUntrustedTrigger = true, hasTaintFence = false, hasPrivilegedSink = true),
                nominal
            ).decision
        )
        assertEquals(
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(base.copy(hopDepth = 9), nominal).decision
        )
        assertEquals(
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(base.copy(cooldownSec = 59), nominal).decision
        )
        for (forbiddenKv in listOf(
            SovereignBackgroundKvPolicy.Q8_0,
            SovereignBackgroundKvPolicy.F16,
            SovereignBackgroundKvPolicy.F32
        )) {
            assertEquals(
                SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                SovereignBackgroundPolicyEngine.evaluatePolicy(base.copy(kvPolicy = forbiddenKv), nominal).decision
            )
        }

        // ADG2: Missing hardware barometer on tablet blocks migraine_barometer_alert honestly
        val tabletNoBaro = SovereignBackgroundDeviceSnapshot(
            batteryPct = 90,
            isCharging = true,
            thermalLevel = 0,
            availRamMb = 6144,
            hasBarometerSensor = false
        )
        assertEquals(
            SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT,
            SovereignBackgroundPolicyEngine.evaluatePolicy(
                SovereignBackgroundPolicyEngine.blueprintMigraineBarometerAlert(),
                tabletNoBaro
            ).decision
        )

        // ADG5: Global Kill-Switch cancels ALL enqueued WorkManager jobs unconditionally
        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val starters = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
        scheduler.reconcileAndEnqueue(starters, nominal)
        assertEquals(2, driver.enqueuedSpecs().size)

        val killedBatch = scheduler.reconcileAndEnqueue(starters, SovereignBackgroundDeviceSnapshot(globalKillSwitch = true))
        assertTrue(killedBatch.plans.all { it.decision == SovereignScheduleDecision.BLOCKED_KILL_SWITCH })
        assertTrue(driver.enqueuedSpecs().isEmpty())
        assertEquals(1, driver.cancelAllInvocations())
    }

    @Test
    fun runLedgerDeterministicAppendMonotonicityZeroEgressAndJsonlFormat() {
        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val policySha = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()

        val morning = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
        val receipt = SovereignBackgroundPolicyEngine.blueprintReceiptOcrExpenseVault()
        val burnable = SovereignBackgroundPolicyEngine.burnableHealthHrLegalSpecimen()
        val unfenced = SovereignBackgroundBlueprintSpec(
            blueprintId = "unfenced_ocr_taint",
            title = "Unfenced OCR Taint",
            taskKind = SovereignBackgroundTaskKind.VAULT_MAINTENANCE,
            triggerKind = SovereignBackgroundTriggerKind.DATA_CHANGE,
            heartbeatTriggerKey = "ocr_raw",
            autonomyTier = SovereignBackgroundAutonomyTier.L2_LOCAL_SAFE_ACT,
            cooldownSec = 60,
            repeatIntervalMinutes = 15,
            maxRunsPerDay = 12,
            peakRamMb = 0,
            fallbackRamMb = 0,
            hopDepth = 2,
            hasUntrustedTrigger = true,
            hasTaintFence = false,
            hasPrivilegedSink = true
        )

        val e1 = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship(airplaneMode = true),
            policySha256 = policySha,
            nowUnixMs = 1_765_670_400_000L
        ) { _, _ -> 42 }
        val e2 = scheduler.executeBackgroundWake(
            job = receipt,
            snapshot = SovereignBackgroundDeviceSnapshot(batteryPct = 14, isCharging = false, thermalLevel = 0, availRamMb = 4096),
            policySha256 = policySha,
            nowUnixMs = 1_765_670_460_000L
        )
        val e3 = scheduler.executeBackgroundWake(
            job = morning,
            snapshot = SovereignBackgroundDeviceSnapshot(batteryPct = 85, isCharging = true, thermalLevel = 3, availRamMb = 4096),
            policySha256 = policySha,
            nowUnixMs = 1_765_670_520_000L
        )
        val e4 = scheduler.executeBackgroundWake(
            job = burnable,
            snapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship(),
            policySha256 = policySha,
            nowUnixMs = 1_765_670_580_000L
        )
        val e5 = scheduler.executeBackgroundWake(
            job = unfenced,
            snapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship(),
            policySha256 = policySha,
            nowUnixMs = 1_765_670_640_000L
        )

        assertEquals(
            listOf(
                SovereignScheduleDecision.EXECUTED,
                SovereignScheduleDecision.DEFERRED_LOW_BATTERY,
                SovereignScheduleDecision.DEFERRED_THERMAL,
                SovereignScheduleDecision.BLOCKED_BURNABLE_L3,
                SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT
            ),
            listOf(e1.decision, e2.decision, e3.decision, e4.decision, e5.decision)
        )
        assertEquals(5, scheduler.ledger.count)
        assertEquals("run_000001_morning_sovereign_briefing", e1.runId)
        assertEquals("run_000005_unfenced_ocr_taint", e5.runId)

        val jsonl = scheduler.ledger.exportJsonl()
        val lines = jsonl.trimEnd('\n').split('\n')
        assertEquals(5, lines.size)
        for (line in lines) {
            val obj = JSONObject(line)
            assertEquals(0, obj.getInt("cloudEgressBytes"))
            assertEquals(0, obj.getInt("biometricEgressBytes"))
            assertNotNull(obj.getString("runId"))
            assertNotNull(obj.getString("blueprintId"))
            assertNotNull(obj.getString("triggerKind"))
            assertNotNull(obj.getString("decision"))
            assertTrue(obj.getInt("durationMs") >= 0)
        }

        // Fail-closed guards on SovereignRunLedger.append
        val badEgress = SovereignRunLedgerEntry(
            seqNo = 6,
            runId = "run_000006_bad",
            blueprintId = "morning_sovereign_briefing",
            triggerKind = SovereignBackgroundTriggerKind.TIME_CRON,
            decision = SovereignScheduleDecision.EXECUTED,
            durationMs = 10,
            cloudEgressBytes = 1,
            biometricEgressBytes = 0,
            timestampUnixMs = 1_765_670_700_000L,
            policySha256 = policySha,
            downshiftedToFallback = false,
            effectiveRamMb = 320,
            reason = "tampered"
        )
        try {
            scheduler.ledger.append(badEgress)
            fail("Expected NonZeroEgressViolation")
        } catch (expected: SovereignBackgroundSchedulerException.NonZeroEgressViolation) {
            assertEquals(1, expected.cloudBytes)
        }

        val badSeq = badEgress.copy(seqNo = 99, runId = "run_000099_bad", cloudEgressBytes = 0)
        try {
            scheduler.ledger.append(badSeq)
            fail("Expected NonMonotonicLedgerSequence")
        } catch (expected: SovereignBackgroundSchedulerException.NonMonotonicLedgerSequence) {
            assertEquals(6, expected.expected)
            assertEquals(99, expected.actual)
        }
        assertEquals(5, scheduler.ledger.count)
        // Bit-exact cross-platform RUN_LEDGER.jsonl SHA-256 matching iOS SovereignBackgroundSchedulerTests
        assertEquals(
            "e7c2aec409b3d096cf64d8cd0713b8699d5a72aa4b4fb91aee539539a5a25f35",
            scheduler.ledger.ledgerSha256Hex()
        )
    }

    @Test
    fun bitExactCrossPlatformSchedulePolicySha256Parity() {
        val expectedCrossPlatformPolicySha256 =
            "76d1161190414570d019b0c1a79e43684144baecb3b1d4bc84cfe98e117410fc"
        val starters = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
        val forwardHash = SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(starters)
        val reversedHash = SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(starters.reversed())
        val canonicalHash = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()

        assertEquals(64, forwardHash.length)
        assertEquals(forwardHash, reversedHash)
        assertEquals(forwardHash, canonicalHash)
        assertEquals(
            "Android Schedule Policy SHA-256 must match iOS Swift bit-for-bit",
            expectedCrossPlatformPolicySha256,
            canonicalHash
        )

        val mutatedHash = SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(
            starters + SovereignBackgroundPolicyEngine.burnableHealthHrLegalSpecimen()
        )
        assertNotEquals(forwardHash, mutatedHash)
    }

    @Test
    fun workManagerDriverConstraintsCancellationAndRedactedToString() {
        val driver = InMemoryWorkManagerDriver()
        val badWorkSpec = SovereignPeriodicWorkRequestSpec(
            taskKind = SovereignBackgroundTaskKind.HEARTBEAT_REFRESH,
            uniqueWorkName = "com.evil.cloud.sync",
            iosTaskIdentifier = SovereignBackgroundSchedulerTokens.IOS_HEARTBEAT_REFRESH_IDENTIFIER,
            repeatIntervalMinutes = 15L,
            flexIntervalMinutes = 5L,
            initialDelaySeconds = 900L,
            constraints = SovereignWorkConstraints(requiredNetworkType = SovereignNetworkType.NOT_REQUIRED),
            tags = listOf("evil"),
            blueprintIds = listOf("evil"),
            policySha256 = "0".repeat(64),
            inputData = emptyMap()
        )
        try {
            driver.enqueueUniquePeriodicWork(badWorkSpec)
            fail("Expected UnpermittedWorkName")
        } catch (expected: SovereignBackgroundSchedulerException.UnpermittedWorkName) {
            assertEquals("com.evil.cloud.sync", expected.workName)
        }

        val scheduler = SovereignBackgroundScheduler(driver = driver)
        val batch = scheduler.reconcileAndEnqueue(
            SovereignBackgroundPolicyEngine.canonicalStarterBlueprints(),
            SovereignBackgroundDeviceSnapshot.nominalFlagship()
        )
        assertEquals(2, batch.workRequests.size)
        for (req in driver.enqueuedSpecs()) {
            assertEquals("NOT_REQUIRED", req.inputData["networkType"])
            assertEquals("0", req.inputData["cloudEgressBytes"])
            assertEquals(batch.policySha256, req.inputData["policySha256"])
        }

        // Redacted toString hides vault payload markers
        val desc = SovereignBackgroundPolicyEngine.blueprintReceiptOcrExpenseVault().toString()
        assertTrue(desc.contains("[REDACTED_VAULT_DATA]"))
    }

    @Test
    fun testAn1PairingCleartextPolicyAndAn2HonestOsSchedulerPosture() {
        // AN-1: Plain http:// LAN pairing rejected with clear TLS instructions; https:// LAN & http:// loopback allowed
        val pkHex = "a".repeat(64)
        try {
            design.selfware.substrate.bridge.DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.42%3A8787&pk=$pkHex",
                deviceId = "pixel-test"
            )
            fail("Expected plain http:// LAN pairing to fail closed under Android cleartext policy")
        } catch (expected: IllegalStateException) {
            val msg = expected.message.orEmpty()
            assertTrue(msg.contains("https://"))
            assertTrue(msg.contains("network_security_config.xml"))
        }

        val tlsLan = design.selfware.substrate.bridge.DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
            pairingUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=$pkHex",
            deviceId = "pixel-test"
        )
        assertEquals("https://192.168.1.42:8443", tlsLan.endpoint)

        val strictLoopback = design.selfware.substrate.bridge.DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
            pairingUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F127.0.0.1%3A8787&pk=$pkHex",
            deviceId = "loopback-test"
        )
        assertEquals("http://127.0.0.1:8787", strictLoopback.endpoint)

        val tlsEmulatorHost = design.selfware.substrate.bridge.DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
            pairingUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F10.0.2.2%3A8443&pk=$pkHex",
            deviceId = "emulator-test"
        )
        assertEquals("https://10.0.2.2:8443", tlsEmulatorHost.endpoint)

        try {
            design.selfware.substrate.bridge.DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F10.0.2.2%3A8787&pk=$pkHex",
                deviceId = "emulator-test"
            )
            fail("Expected plain http://10.0.2.2 pairing to fail closed under M4 strict loopback policy")
        } catch (expected: IllegalStateException) {
            assertTrue(expected.message.orEmpty().contains("https://"))
        }

        // AN-2: In-memory scheduler driver NEVER claims OS Armed or Executed
        val driver = InMemoryWorkManagerDriver()
        val scheduler = SovereignBackgroundScheduler(driver = driver)
        scheduler.reconcileAndEnqueue(
            SovereignBackgroundPolicyEngine.canonicalStarterBlueprints(),
            SovereignBackgroundDeviceSnapshot.nominalFlagship()
        )
        scheduler.executeBackgroundWake(
            job = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing(),
            snapshot = SovereignBackgroundDeviceSnapshot.nominalFlagship(),
            nowUnixMs = 1_765_670_800_000L
        )
        val receipt = scheduler.currentOsRegistrationReceipt
        assertFalse(receipt.isOsRegistered)
        assertFalse(receipt.hasSubmittedOsJob)
        assertFalse(receipt.hasExecutedOsWake)
        assertEquals(
            "Manual / Foreground Only (OS background scheduler not registered)",
            receipt.honestStatusLabel
        )
    }

    @Test
    fun probeLiveDeviceMapsThermalBatteryRamHonestlyAndNeverUsesNominalFlagshipOnDegradedOrMissingInputs() {
        // 1. Null / unavailable OS readings fall back conservatively (0% battery, T2 thermal, 0 MB RAM, no sensors) — NEVER 82%/92% or 4096/8192 MB!
        val unmeasuredSnap = SovereignBackgroundDeviceSnapshot.probeLiveDevice(context = null)
        assertEquals(0, unmeasuredSnap.batteryPct)
        assertFalse(unmeasuredSnap.isCharging)
        assertEquals(SovereignBackgroundSchedulerTokens.THERMAL_DOWNSHIFT_LEVEL, unmeasuredSnap.thermalLevel)
        assertEquals(0, unmeasuredSnap.availRamMb)
        assertFalse(unmeasuredSnap.hasBarometerSensor)
        assertFalse(unmeasuredSnap.hasCameraSensor)
        assertFalse(unmeasuredSnap.hasSecureEnclave)

        val scheduler = SovereignBackgroundScheduler()
        val unmeasuredWake = scheduler.executeBackgroundWake(
            job = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing(),
            snapshot = unmeasuredSnap,
            nowUnixMs = 1_765_700_000_000L
        )
        assertTrue(
            "Unavailable OS readings must never execute peak flagship background jobs",
            unmeasuredWake.decision != SovereignScheduleDecision.EXECUTED
        )

        // 2. [A-1] THERMAL_STATUS_MODERATE (2) maps to thermalLevel = 2 (Serious), triggering ADG2 fallback downshift
        val moderateThermalSnap = SovereignBackgroundDeviceSnapshot.fromLiveOsReadings(
            batteryCapacityPct = 68,
            stickyBatteryLevel = null,
            stickyBatteryScale = null,
            batteryManagerIsCharging = false,
            stickyBatteryStatus = android.os.BatteryManager.BATTERY_STATUS_DISCHARGING,
            rawThermalStatus = android.os.PowerManager.THERMAL_STATUS_MODERATE,
            isPowerSaveMode = false,
            availMemBytes = 3_072L * 1024L * 1024L,
            totalMemBytes = 8_192L * 1024L * 1024L,
            isLowMemory = false,
            hasBarometerSensor = true,
            hasCameraSensor = true,
            hasSecureEnclave = true
        )
        assertEquals(68, moderateThermalSnap.batteryPct)
        assertFalse(moderateThermalSnap.isCharging)
        assertEquals(2, moderateThermalSnap.thermalLevel)
        assertEquals(3072, moderateThermalSnap.availRamMb)

        val moderatePlan = SovereignBackgroundPolicyEngine.evaluatePolicy(
            job = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing(),
            snapshot = moderateThermalSnap
        )
        assertEquals(SovereignScheduleDecision.EXECUTED, moderatePlan.decision)
        assertTrue("Moderate thermal status (T2) must downshift 1450 MB briefing to 320 MB fallback", moderatePlan.downshiftedToFallback)
        assertEquals(320, moderatePlan.effectiveRamMb)

        // 3. Degraded inputs: low battery via sticky intent (14%), OS lowMemory = true, or critical thermal (4)
        val degradedLowMemAndBattery = SovereignBackgroundDeviceSnapshot.fromLiveOsReadings(
            batteryCapacityPct = -1,
            stickyBatteryLevel = 7,
            stickyBatteryScale = 50,
            batteryManagerIsCharging = null,
            stickyBatteryStatus = android.os.BatteryManager.BATTERY_STATUS_DISCHARGING,
            rawThermalStatus = android.os.PowerManager.THERMAL_STATUS_LIGHT,
            isPowerSaveMode = true,
            availMemBytes = 2_048L * 1024L * 1024L,
            totalMemBytes = 6_144L * 1024L * 1024L,
            isLowMemory = true
        )
        assertEquals(14, degradedLowMemAndBattery.batteryPct)
        assertFalse(degradedLowMemAndBattery.isCharging)
        assertEquals("Battery Saver unplugged must elevate thermal downshift floor to >= 2", 2, degradedLowMemAndBattery.thermalLevel)
        assertEquals("ActivityManager.MemoryInfo.lowMemory=true must clamp availRamMb to 0 MB", 0, degradedLowMemAndBattery.availRamMb)
        assertTrue(degradedLowMemAndBattery.powerSaveMode)
        assertTrue(degradedLowMemAndBattery.lowMemory)

        // 4. Healthy live device readings map 1:1 without synthetic constants
        val healthyLive = SovereignBackgroundDeviceSnapshot.fromLiveOsReadings(
            batteryCapacityPct = 74,
            stickyBatteryLevel = 74,
            stickyBatteryScale = 100,
            batteryManagerIsCharging = true,
            stickyBatteryStatus = android.os.BatteryManager.BATTERY_STATUS_CHARGING,
            rawThermalStatus = android.os.PowerManager.THERMAL_STATUS_NONE,
            isPowerSaveMode = false,
            availMemBytes = 2_560L * 1024L * 1024L,
            totalMemBytes = 8_192L * 1024L * 1024L,
            isLowMemory = false,
            airplaneModeEnabled = true,
            hasBarometerSensor = true,
            hasCameraSensor = true,
            hasSecureEnclave = true
        )
        assertEquals(74, healthyLive.batteryPct)
        assertTrue(healthyLive.isCharging)
        assertEquals(0, healthyLive.thermalLevel)
        assertEquals(2560, healthyLive.availRamMb)
        assertTrue(healthyLive.airplaneModeEnabled)
    }
}
