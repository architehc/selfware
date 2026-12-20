package design.selfware.substrate

import design.selfware.substrate.ui.ComposableSynergyCatalog
import design.selfware.substrate.ui.GoldenRuleCandidate
import design.selfware.substrate.ui.HeartbeatAutonomyLevel
import design.selfware.substrate.ui.HeartbeatPipelineAndSynergyState
import design.selfware.substrate.ui.HeartbeatQuickTestPreset
import design.selfware.substrate.ui.HeartbeatSpatialMode
import design.selfware.substrate.ui.HeartbeatStudioPixelMetrics
import design.selfware.substrate.ui.HeartbeatStudioTab
import design.selfware.substrate.ui.HeartbeatStudioTokens
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.PipelineDemoPreset
import design.selfware.substrate.ui.SovereignHeartbeatContext
import design.selfware.substrate.ui.SovereignHeartbeatEvaluator
import design.selfware.substrate.ui.SovereignHeartbeatOutcome
import design.selfware.substrate.ui.SynergyPolymorphicViewMode
import design.selfware.substrate.ui.SynergyTaintState
import design.selfware.substrate.ui.VerifiedEtlPipelineEngine
import design.selfware.substrate.ui.VerifiedHeartbeatBiometricReceipt
import design.selfware.substrate.ui.VerifiedPipelineDecision
import design.selfware.substrate.ui.VerifiedPipelineLedger
import design.selfware.substrate.ui.VerifiedPipelineRecord
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.spec.ECGenParameterSpec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM unit test suite verifying 1:1 cross-platform parity with iOS & Lean 4 (`HB1`, `ETL1`, `SPATIAL1`) for:
 * 1. Sovereign Heartbeat (`HEARTBEAT.md`, zero-token pre-filter, thermal/battery circuit breaker,
 *    headless `L3` hard block, taint quarantine, `L0–L3` autonomy matrix, and 4 quick-test presets).
 * 2. 6-Stage Verified Local Data Pipeline (`ETL1`: integer minor-unit cent conservation,
 *    idempotent SHA-256 dedup, Hospital EOB 1-cent mismatch routing to inline Human Review + Fix & Pin,
 *    and Golden-Set regression promotion gate).
 * 3. All 12 Novel Composable Cross-Domain Synergies (`0 B` cloud egress, monotonic taint lattice,
 *    typed 4-step chains, live splicing, 4 polymorphic views) and `SPATIAL1` >= 92% pixel preservation.
 */
class HeartbeatPipelineAndSynergyUnitTest {

    companion object {
        private const val GOLDEN_GROCERY_RECEIPT_SHA256 =
            "47785be177995cd258845be41b06006a7b7ff54afc757b664617fd1e1c498fa9"

        private fun generateTestP256KeyPair(): KeyPair =
            KeyPairGenerator.getInstance("EC").apply {
                initialize(ECGenParameterSpec("secp256r1"))
            }.generateKeyPair()
    }

    @Test
    fun hb1SovereignHeartbeatZeroTokenPrefilterThermalDeferralHeadlessL3BlockAndTaintQuarantine() {
        // 1. Zero-cost pre-filter: no delta ALWAYS returns SILENT_HEARTBEAT_OK with 0 tokens & 0 B egress
        for (level in HeartbeatAutonomyLevel.entries) {
            for (taint in listOf(false, true)) {
                val ctx = SovereignHeartbeatContext(
                    inActiveHours = true,
                    thermalState = 0,
                    batteryPct = 80,
                    pluggedIn = false,
                    prefilterDeltaDetected = false,
                    taintPresent = taint,
                    requestedLevel = level,
                    liveHumanBiometricApproved = false,
                    llmTokenCap = 256
                )
                val res = SovereignHeartbeatEvaluator.evaluate(ctx)
                assertEquals(SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK, res.outcome)
                assertEquals(0, res.llmTokensUsed)
                assertEquals(0, res.ambientEgressBytes)
                assertFalse(res.mutatedLocalState)
                assertFalse(res.executedL3)
                assertEquals("HEARTBEAT_OK (0 LLM Tokens · 0 mW)", res.honestBadgeLabel)
            }
        }

        // 2. Thermal >= 3 defers unconditionally (even plugged in at 100%)
        val thermal3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 3, batteryPct = 85, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY, thermal3.outcome)
        assertEquals(0, thermal3.llmTokensUsed)
        assertEquals(0, thermal3.ambientEgressBytes)
        assertFalse(thermal3.mutatedLocalState)

        val thermal4Plugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 4, batteryPct = 100, pluggedIn = true,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY, thermal4Plugged.outcome)
        assertEquals(0, thermal4Plugged.llmTokensUsed)

        // 3. Battery boundaries: 14% unplugged defers; 14% plugged allowed; 15% unplugged allowed
        val bat14Unplugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 14, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY, bat14Unplugged.outcome)
        assertEquals(0, bat14Unplugged.llmTokensUsed)

        val bat14Plugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 14, pluggedIn = true,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.EXECUTED_LOCAL_ZERO_EGRESS, bat14Plugged.outcome)
        assertEquals(256, bat14Plugged.llmTokensUsed)
        assertTrue(bat14Plugged.mutatedLocalState)
        assertEquals(0, bat14Plugged.ambientEgressBytes)

        val bat15Unplugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 1, batteryPct = 15, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
                liveHumanBiometricApproved = false, llmTokenCap = 128
            )
        )
        assertEquals(SovereignHeartbeatOutcome.EXECUTED_LOCAL_ZERO_EGRESS, bat15Unplugged.outcome)
        assertEquals(128, bat15Unplugged.llmTokensUsed)
        assertTrue(bat15Unplugged.mutatedLocalState)

        // 4. Headless L3 ALWAYS hard blocked
        val headlessL3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 90, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.BLOCKED_AUTONOMOUS_L3, headlessL3.outcome)
        assertTrue(headlessL3.isHardBlocked)
        assertEquals(0, headlessL3.llmTokensUsed)
        assertFalse(headlessL3.mutatedLocalState)
        assertFalse(headlessL3.executedL3)

        // 5. Taint blocks autonomous L1 AND biometric L3, while permitting non-mutating L2 review card capped at 256
        val taintedL1 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 90, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = true,
                requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.BLOCKED_TAINT_INJECTION, taintedL1.outcome)
        assertTrue(taintedL1.isHardBlocked)
        assertEquals(0, taintedL1.llmTokensUsed)
        assertFalse(taintedL1.mutatedLocalState)

        val p256KeyPair = generateTestP256KeyPair()
        val validP256Receipt = VerifiedHeartbeatBiometricReceipt.signWithP256KeyPair(
            blueprintId = VerifiedHeartbeatBiometricReceipt.DEFAULT_BLUEPRINT_ID,
            nonce = "a1b2c3d4e5f60718293a4b5c6d7e8f90",
            timestampMs = 1_760_000_000_000L,
            keyPair = p256KeyPair
        )

        val taintedL3Bio = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 90, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = true,
                requestedLevel = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
                biometricReceipt = validP256Receipt, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.BLOCKED_TAINT_INJECTION, taintedL3Bio.outcome)
        assertFalse(taintedL3Bio.executedL3)
        assertFalse(taintedL3Bio.mutatedLocalState)

        val taintedL2 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 90, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = true,
                requestedLevel = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
                liveHumanBiometricApproved = false, llmTokenCap = 512
            )
        )
        assertEquals(SovereignHeartbeatOutcome.SURFACED_REVIEW_CARD, taintedL2.outcome)
        assertEquals(256, taintedL2.llmTokensUsed)
        assertFalse(taintedL2.mutatedLocalState)
        assertEquals("QUIET PULSE CARD (L2)", taintedL2.honestBadgeLabel)

        // 6. Quiet hours silent, L0 Observe silent, Biometric untainted L3 executes locally
        val quietL2 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = false, thermalState = 0, batteryPct = 90, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK, quietL2.outcome)
        assertEquals(0, quietL2.llmTokensUsed)

        val l0Active = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 80, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L0_OBSERVE,
                liveHumanBiometricApproved = false, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK, l0Active.outcome)
        assertEquals(0, l0Active.llmTokensUsed)
        assertFalse(l0Active.mutatedLocalState)

        val liveBioL3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours = true, thermalState = 0, batteryPct = 90, pluggedIn = false,
                prefilterDeltaDetected = true, taintPresent = false,
                requestedLevel = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
                biometricReceipt = validP256Receipt, llmTokenCap = 256
            )
        )
        assertEquals(SovereignHeartbeatOutcome.EXECUTED_LOCAL_ZERO_EGRESS, liveBioL3.outcome)
        assertEquals(256, liveBioL3.llmTokensUsed)
        assertEquals(0, liveBioL3.ambientEgressBytes)
        assertTrue(liveBioL3.mutatedLocalState)
        assertTrue(liveBioL3.executedL3)

        // 7. All 4 One-Tap Quick-Test Presets match exact Lean HB1 outcomes
        assertEquals(4, HeartbeatQuickTestPreset.entries.size)
        var studio = HeartbeatPipelineAndSynergyState.sampleDeterministicState()
        for (preset in HeartbeatQuickTestPreset.entries) {
            studio = studio.applyQuickTest(preset)
            assertEquals(preset.expectedOutcome, studio.heartbeatResult.outcome)
            assertEquals(0, studio.heartbeatResult.ambientEgressBytes)
        }
    }

    @Test
    fun etl1IntegerCentConservationMismatchHumanReviewIdempotentDedupAndGoldenRegressionGate() {
        // 1. Clean Grocery Receipt ($42.50 + $3.40 tax == $45.90) commits cleanly with bit-exact iOS SHA-256
        val clean = PipelineDemoPreset.CLEAN_GROCERY_RECEIPT.makeRecord()
        assertEquals(4250, clean.lineItemsSumCents)
        assertEquals(340, clean.taxCents)
        assertEquals(4590, clean.declaredTotalCents)
        assertTrue(VerifiedEtlPipelineEngine.conservationHolds(clean))
        assertEquals(0, clean.discrepancyCents)
        assertEquals("$45.90", VerifiedEtlPipelineEngine.formatCents(clean.declaredTotalCents))
        assertEquals(GOLDEN_GROCERY_RECEIPT_SHA256, clean.sourceSha256Hex)

        val freshLedger = VerifiedPipelineLedger()
        val (dec1, ledger1) = VerifiedEtlPipelineEngine.ingestRecord(freshLedger, clean)
        assertEquals(VerifiedPipelineDecision.COMMITTED_VERIFIED, dec1)
        assertEquals(1, dec1.recordsAdded)
        assertEquals(1, ledger1.committedCount)
        assertEquals(0, ledger1.ambientEgressBytes)

        // 2. Duplicate PDF Replay with identical SHA-256 is strictly idempotent (0 duplicates)
        val replay = PipelineDemoPreset.DUPLICATE_PDF_REPLAY.makeRecord()
        assertEquals(clean.sourceSha256Hex, replay.sourceSha256Hex)
        val (dec2, ledger2) = VerifiedEtlPipelineEngine.ingestRecord(ledger1, replay)
        assertEquals(VerifiedPipelineDecision.SKIP_DUPLICATE_IDEMPOTENT, dec2)
        assertEquals(0, dec2.recordsAdded)
        assertEquals(1, ledger2.committedCount)
        assertEquals(1, ledger2.duplicateSkipsCount)
        assertEquals(0, ledger2.ambientEgressBytes)

        // 3. Hospital EOB 1-cent mismatch NEVER commits silently -> ROUTED_TO_HUMAN_REVIEW
        val eob = PipelineDemoPreset.HOSPITAL_EOB_MISMATCH.makeRecord()
        assertEquals(22700, eob.lineItemsSumCents)
        assertEquals(22701, eob.declaredTotalCents)
        assertFalse(VerifiedEtlPipelineEngine.conservationHolds(eob))
        assertEquals(1, eob.discrepancyCents)
        assertEquals("+$0.01", VerifiedEtlPipelineEngine.formatCents(eob.discrepancyCents, signed = true))

        val (eobDec, ledger3) = VerifiedEtlPipelineEngine.ingestRecord(ledger2, eob)
        assertEquals(VerifiedPipelineDecision.ROUTED_TO_HUMAN_REVIEW, eobDec)
        assertNotEquals(VerifiedPipelineDecision.COMMITTED_VERIFIED, eobDec)
        assertEquals(0, eobDec.recordsAdded)
        assertEquals(1, ledger3.committedCount)
        assertEquals(1, ledger3.reviewQueueCount)

        // 4. Discount conservation, ungrounded span review, invalid schema rejection
        val validDiscount = VerifiedPipelineRecord(
            id = "rec_disc", title = "Discount", canonicalPayload = "disc",
            lineItemsSumCents = 2500, taxCents = 200, discountCents = 300, declaredTotalCents = 2400,
            spanGrounded = true, schemaValid = true, alreadySeenHash = false
        )
        assertEquals(VerifiedPipelineDecision.COMMITTED_VERIFIED, VerifiedEtlPipelineEngine.evaluateRecord(validDiscount))

        val ungrounded = VerifiedPipelineRecord(
            id = "rec_ungrounded", title = "Ungrounded", canonicalPayload = "ungrounded",
            lineItemsSumCents = 1000, taxCents = 80, discountCents = 0, declaredTotalCents = 1080,
            spanGrounded = false, schemaValid = true, alreadySeenHash = false
        )
        assertEquals(VerifiedPipelineDecision.ROUTED_TO_HUMAN_REVIEW, VerifiedEtlPipelineEngine.evaluateRecord(ungrounded))

        val invalidSchema = VerifiedPipelineRecord(
            id = "rec_bad_schema", title = "Invalid Schema", canonicalPayload = "bad_schema",
            lineItemsSumCents = 1000, taxCents = 80, discountCents = 0, declaredTotalCents = 1080,
            spanGrounded = true, schemaValid = false, alreadySeenHash = false
        )
        assertEquals(VerifiedPipelineDecision.REJECTED_INVALID_SCHEMA, VerifiedEtlPipelineEngine.evaluateRecord(invalidSchema))

        // 5. Mixed batch preserves exact counts and 0 B ambient egress
        val batchLedger = VerifiedEtlPipelineEngine.ingestBatch(
            VerifiedPipelineLedger(),
            listOf(clean, replay, eob, invalidSchema)
        )
        assertEquals(1, batchLedger.committedCount)
        assertEquals(1, batchLedger.duplicateSkipsCount)
        assertEquals(1, batchLedger.reviewQueueCount)
        assertEquals(1, batchLedger.rejectedCount)
        assertEquals(0, batchLedger.ambientEgressBytes)

        // 6. Inline 1-Tap "Fix & Pin as Golden Test Case" reconciles cents, commits, and pins Golden Case
        val studio = HeartbeatPipelineAndSynergyState.sampleDeterministicState(selectedTab = HeartbeatStudioTab.DATA_PIPELINE)
        val goldenBefore = studio.ledger.pinnedGoldenCases.size
        val committedBefore = studio.ledger.committedCount
        val (fixedState, fixDecision) = studio.fixMismatchAndPinAsGoldenCase()
        assertEquals(VerifiedPipelineDecision.COMMITTED_VERIFIED, fixDecision)
        assertTrue(VerifiedEtlPipelineEngine.conservationHolds(fixedState.activeRecord))
        assertEquals(committedBefore + 1, fixedState.ledger.committedCount)
        assertEquals(goldenBefore + 1, fixedState.ledger.pinnedGoldenCases.size)
        assertEquals(1, fixedState.ledger.pinnedGoldenCases.last().originalDiscrepancyCents)

        // 7. Golden-Set Regression Gate exact Lean boundaries
        assertTrue(
            VerifiedEtlPipelineEngine.canPromotePipelineRule(
                GoldenRuleCandidate("pass_9950", goldenAccuracyBps = 9950, minRequiredBps = 9500, conservationFails = 0)
            )
        )
        assertTrue(
            VerifiedEtlPipelineEngine.canPromotePipelineRule(
                GoldenRuleCandidate("exact_9500", goldenAccuracyBps = 9500, minRequiredBps = 9500, conservationFails = 0)
            )
        )
        assertFalse(
            VerifiedEtlPipelineEngine.canPromotePipelineRule(
                GoldenRuleCandidate("drop_9499", goldenAccuracyBps = 9499, minRequiredBps = 9500, conservationFails = 0)
            )
        )
        assertFalse(
            VerifiedEtlPipelineEngine.canPromotePipelineRule(
                GoldenRuleCandidate("cent_fail", goldenAccuracyBps = 10000, minRequiredBps = 9500, conservationFails = 1)
            )
        )
    }

    @Test
    fun allTwelveSynergiesZeroEgressMonotonicTaintPolymorphicViewsAndSpatial1BoundsMatchIosParity() {
        val synergies = ComposableSynergyCatalog.allSynergies
        assertEquals(12, synergies.size)
        assertEquals(12, synergies.map { it.id }.toSet().size)

        synergies.forEachIndexed { idx, syn ->
            assertEquals(idx + 1, syn.index)
            assertEquals("Synergy ${syn.id} must maintain 0 B cloud egress", 0, syn.cloudEgressBytes)
            val plan = ComposableSynergyCatalog.splice(primary = syn, partner = null)
            assertEquals(0, plan.totalCloudEgressBytes)
            assertEquals(listOf("Source", "Formal Guard", "Canonical State", "View"), plan.chainSteps.map { it.stage })
            for (mode in SynergyPolymorphicViewMode.entries) {
                val md = ComposableSynergyCatalog.renderCanonicalMarkdown(plan, mode)
                assertTrue(md.contains(syn.id))
                assertTrue(md.contains(HeartbeatStudioTokens.ZERO_BYTES_NBSP))
            }
        }

        // Monotonic taint lattice join: Clean v Tainted = Tainted (never downgrades!)
        assertEquals(SynergyTaintState.CLEAN, SynergyTaintState.join(SynergyTaintState.CLEAN, SynergyTaintState.CLEAN))
        assertEquals(SynergyTaintState.TAINTED_HUMAN_GATE, SynergyTaintState.join(SynergyTaintState.CLEAN, SynergyTaintState.TAINTED_HUMAN_GATE))
        assertEquals(SynergyTaintState.TAINTED_HUMAN_GATE, SynergyTaintState.join(SynergyTaintState.TAINTED_HUMAN_GATE, SynergyTaintState.CLEAN))
        assertEquals(SynergyTaintState.TAINTED_HUMAN_GATE, SynergyTaintState.join(SynergyTaintState.TAINTED_HUMAN_GATE, SynergyTaintState.TAINTED_HUMAN_GATE))

        // Splicing Clean Family Estate Kit (#10, L3) with Tainted Medical Bill Guardian (#2) MUST cap autonomy at L2 and preserve 0 B egress
        val cleanEstate = synergies[9]
        val taintedMedical = synergies[1]
        assertEquals(SynergyTaintState.CLEAN, cleanEstate.taintState)
        assertEquals(SynergyTaintState.TAINTED_HUMAN_GATE, taintedMedical.taintState)
        val spliced = ComposableSynergyCatalog.splice(primary = cleanEstate, partner = taintedMedical)
        assertEquals(SynergyTaintState.TAINTED_HUMAN_GATE, spliced.effectiveTaint)
        assertEquals(HeartbeatAutonomyLevel.L2_PROPOSE_CARD, spliced.effectiveAutonomyCeiling)
        assertEquals(0, spliced.totalCloudEgressBytes)

        // SPATIAL1 bounds: >= 92% collapsed pixel preservation, >= 98% immersive focus, RUST-LAYOUT-001 closed
        assertTrue(HeartbeatStudioPixelMetrics.canvasVerticalShare(812f) >= 0.92)
        val compactBudget = HeartbeatStudioPixelMetrics.buildViewportBudget(
            viewportWidth = 375, viewportHeight = 667, rawChromeArea = 25_000,
            mode = HeartbeatSpatialMode.COMPACT_STACK, chromeCollapsed = true,
            containerWidth = 375, requestedCols = 2
        )
        assertTrue(compactBudget.meetsCollapsed92PctFloor)
        assertEquals(1, compactBudget.columns)

        val immersiveBudget = HeartbeatStudioPixelMetrics.buildViewportBudget(
            viewportWidth = 393, viewportHeight = 852, rawChromeArea = 50_000,
            mode = HeartbeatSpatialMode.IMMERSIVE_FOCUS, chromeCollapsed = true,
            containerWidth = 393, requestedCols = 4
        )
        assertTrue(immersiveBudget.meetsImmersive98PctFloor)
        assertEquals(1, immersiveBudget.columns)

        assertFalse(HeartbeatStudioPixelMetrics.canSplitDualPane(699))
        assertTrue(HeartbeatStudioPixelMetrics.canSplitDualPane(700))

        val tabletSplit = HeartbeatStudioPixelMetrics.splitDualPane(
            viewportWidth = 1024, viewportHeight = 768, dividerWidth = 16, leftRatioPct = 35,
            chromeCollapsed = true, rawChromeArea = 40_000, leftReqCols = 4, rightReqCols = 4
        )
        assertEquals(352, tabletSplit.leftBudget.containerWidth)
        assertEquals(1, tabletSplit.leftBudget.columns)
        assertEquals(656, tabletSplit.rightBudget.containerWidth)
        assertEquals(3, tabletSplit.rightBudget.columns)
    }

    @Test
    fun m2BooleanToggleNeverUnlocksL3WhileGenuineP256ReceiptVerifiesAndTamperingFailsClosed() {
        val blueprintId = "hb_vault_l3_sign_v1"
        val nonce = "0123456789abcdef0123456789abcdef"
        val timestampMs = 1_765_000_000_000L

        assertEquals(
            "selfware-heartbeat-l3:v1:hb_vault_l3_sign_v1:0123456789abcdef0123456789abcdef:1765000000000",
            VerifiedHeartbeatBiometricReceipt.canonicalTranscript(blueprintId, nonce, timestampMs)
        )

        // 1. Boolean state alone (liveHumanBiometricApproved = true, biometricReceipt = null) MUST NEVER unlock L3
        val booleanOnlyCtx = SovereignHeartbeatContext(
            inActiveHours = true,
            thermalState = 0,
            batteryPct = 95,
            pluggedIn = true,
            prefilterDeltaDetected = true,
            taintPresent = false,
            requestedLevel = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
            liveHumanBiometricApproved = true,
            blueprintId = blueprintId,
            biometricReceipt = null,
            llmTokenCap = 256
        )
        assertFalse(booleanOnlyCtx.hasVerifiedBiometricReceipt)
        val booleanOnlyRes = SovereignHeartbeatEvaluator.evaluate(booleanOnlyCtx)
        assertEquals(SovereignHeartbeatOutcome.BLOCKED_AUTONOMOUS_L3, booleanOnlyRes.outcome)
        assertEquals(HonestStatusLevel.BLOCKED, booleanOnlyRes.outcome.badgeLevel)
        assertNotEquals(HonestStatusLevel.VERIFIED, booleanOnlyRes.outcome.badgeLevel)
        assertFalse(booleanOnlyRes.executedL3)
        assertFalse(booleanOnlyRes.mutatedLocalState)
        assertEquals(0, booleanOnlyRes.llmTokensUsed)
        val booleanOnlyMd = SovereignHeartbeatEvaluator.renderHeartbeatMarkdownSpec(booleanOnlyCtx, booleanOnlyRes)
        assertTrue(booleanOnlyMd.contains("LOCKED_NO_HEADLESS_L3"))
        assertFalse(booleanOnlyMd.contains("LIVE_HUMAN_APPROVED"))

        // 2. Genuine NIST P-256 ECDSA-SHA256 DER signature verifies cleanly and unlocks untainted L3
        val p256KeyPair = generateTestP256KeyPair()
        val genuineReceipt = VerifiedHeartbeatBiometricReceipt.signWithP256KeyPair(
            blueprintId = blueprintId,
            nonce = nonce,
            timestampMs = timestampMs,
            keyPair = p256KeyPair
        )
        assertTrue(genuineReceipt.verify(expectedBlueprintId = blueprintId, nowEpochMs = timestampMs + 5_000L))

        val verifiedL3Ctx = booleanOnlyCtx.copy(
            liveHumanBiometricApproved = false,
            biometricReceipt = genuineReceipt
        )
        assertTrue(verifiedL3Ctx.hasVerifiedBiometricReceipt)
        val verifiedL3Res = SovereignHeartbeatEvaluator.evaluate(verifiedL3Ctx)
        assertEquals(SovereignHeartbeatOutcome.EXECUTED_LOCAL_ZERO_EGRESS, verifiedL3Res.outcome)
        assertTrue(verifiedL3Res.executedL3)
        assertTrue(verifiedL3Res.mutatedLocalState)
        val verifiedMd = SovereignHeartbeatEvaluator.renderHeartbeatMarkdownSpec(verifiedL3Ctx, verifiedL3Res)
        assertTrue(verifiedMd.contains("P256_RECEIPT_VERIFIED"))

        // 3. Forged / wrong-key / wrong-blueprint / wrong-timestamp / short-nonce receipts all fail closed
        val attackerKeyPair = generateTestP256KeyPair()
        val wrongKeyReceipt = genuineReceipt.copy(
            publicKeySpkiDerHex = VerifiedHeartbeatBiometricReceipt.encodeHex(attackerKeyPair.public.encoded)
        )
        assertFalse(wrongKeyReceipt.verify(expectedBlueprintId = blueprintId))

        val flippedLastNibble = if (genuineReceipt.signatureDerHex.endsWith("0")) "1" else "0"
        val tamperedSigReceipt = genuineReceipt.copy(
            signatureDerHex = genuineReceipt.signatureDerHex.dropLast(1) + flippedLastNibble
        )
        assertFalse(tamperedSigReceipt.verify(expectedBlueprintId = blueprintId))

        assertFalse(genuineReceipt.verify(expectedBlueprintId = "different_blueprint_id"))
        assertFalse(genuineReceipt.copy(timestampMs = timestampMs + 1L).verify(expectedBlueprintId = blueprintId))
        assertFalse(
            genuineReceipt.verify(
                expectedBlueprintId = blueprintId,
                nowEpochMs = timestampMs + VerifiedHeartbeatBiometricReceipt.MAX_RECEIPT_SKEW_MS + 1_000L
            )
        )

        val shortNonceReceipt = VerifiedHeartbeatBiometricReceipt.signWithP256KeyPair(
            blueprintId = blueprintId,
            nonce = "shortnonce",
            timestampMs = timestampMs,
            keyPair = p256KeyPair
        )
        assertFalse(shortNonceReceipt.verify(expectedBlueprintId = blueprintId))

        val tamperedRes = SovereignHeartbeatEvaluator.evaluate(
            verifiedL3Ctx.copy(biometricReceipt = tamperedSigReceipt)
        )
        assertEquals(SovereignHeartbeatOutcome.BLOCKED_AUTONOMOUS_L3, tamperedRes.outcome)
        assertFalse(tamperedRes.executedL3)
        assertFalse(tamperedRes.mutatedLocalState)
    }
}
