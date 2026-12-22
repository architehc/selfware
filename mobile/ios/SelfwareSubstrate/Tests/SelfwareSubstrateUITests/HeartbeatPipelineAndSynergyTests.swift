import CoreGraphics
import CryptoKit
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Sovereign Heartbeat (HB1), Verified 6-Stage Data Pipeline (ETL1) & 12 Composable Synergies iOS Test Suite

final class HeartbeatPipelineAndSynergyTests: XCTestCase {

    // MARK: - 1. HB1 Sovereign Heartbeat Evaluator (Lean 1:1 Conformance + 4 Quick Tests)

    func testHb1SovereignHeartbeatZeroTokenPrefilterThermalDeferralHeadlessL3BlockAndTaintQuarantine() {
        // 1. Pre-filter no delta ALWAYS short-circuits to SilentHeartbeatOk with 0 LLM tokens & 0 B egress
        for level in HeartbeatAutonomyLevel.allCases {
            for taint in [false, true] {
                let ctx = SovereignHeartbeatContext(
                    inActiveHours: true,
                    thermalState: 0,
                    batteryPct: 80,
                    pluggedIn: false,
                    prefilterDeltaDetected: false,
                    taintPresent: taint,
                    requestedLevel: level,
                    liveHumanBiometricApproved: false,
                    llmTokenCap: 256
                )
                let res = SovereignHeartbeatEvaluator.evaluate(ctx)
                XCTAssertEqual(res.outcome, .silentHeartbeatOk)
                XCTAssertEqual(res.llmTokensUsed, 0)
                XCTAssertEqual(res.ambientEgressBytes, 0)
                XCTAssertFalse(res.mutatedLocalState)
                XCTAssertFalse(res.executedL3)
                XCTAssertEqual(res.honestBadgeLabel, "HEARTBEAT_OK (0 LLM Tokens · 0 mW)")
            }
        }

        // 2. Thermal >= 3 defers even if plugged in at 100%
        let thermal3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 3, batteryPct: 85, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l1SafeTransform, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(thermal3.outcome, .deferredThermalOrBattery)
        XCTAssertEqual(thermal3.llmTokensUsed, 0)
        XCTAssertEqual(thermal3.ambientEgressBytes, 0)
        XCTAssertFalse(thermal3.mutatedLocalState)

        let thermal4Plugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 4, batteryPct: 100, pluggedIn: true,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l2ProposeCard, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(thermal4Plugged.outcome, .deferredThermalOrBattery)
        XCTAssertEqual(thermal4Plugged.llmTokensUsed, 0)

        // 3. Battery boundary: 14% unplugged defers; 14% plugged allowed; 15% unplugged allowed
        let bat14Unplugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 14, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l1SafeTransform, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(bat14Unplugged.outcome, .deferredThermalOrBattery)
        XCTAssertEqual(bat14Unplugged.llmTokensUsed, 0)

        let bat14Plugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 14, pluggedIn: true,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l1SafeTransform, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(bat14Plugged.outcome, .executedLocalZeroEgress)
        XCTAssertEqual(bat14Plugged.llmTokensUsed, 256)
        XCTAssertTrue(bat14Plugged.mutatedLocalState)
        XCTAssertEqual(bat14Plugged.ambientEgressBytes, 0)

        let bat15Unplugged = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 1, batteryPct: 15, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l1SafeTransform, liveHumanBiometricApproved: false, llmTokenCap: 128
            )
        )
        XCTAssertEqual(bat15Unplugged.outcome, .executedLocalZeroEgress)
        XCTAssertEqual(bat15Unplugged.llmTokensUsed, 128)
        XCTAssertTrue(bat15Unplugged.mutatedLocalState)

        // 4. Headless L3 ALWAYS hard blocked (even untainted, cool, active hours)
        let headlessL3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l3IrreversibleOrValue, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(headlessL3.outcome, .blockedAutonomousL3)
        XCTAssertTrue(headlessL3.isHardBlocked)
        XCTAssertEqual(headlessL3.llmTokensUsed, 0)
        XCTAssertFalse(headlessL3.mutatedLocalState)
        XCTAssertFalse(headlessL3.executedL3)

        // 5. Taint blocks autonomous L1 AND even biometric L3, while permitting non-mutating L2 review card (capped at 256)
        let taintedL1 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: true,
                requestedLevel: .l1SafeTransform, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(taintedL1.outcome, .blockedTaintInjection)
        XCTAssertTrue(taintedL1.isHardBlocked)
        XCTAssertEqual(taintedL1.llmTokensUsed, 0)
        XCTAssertFalse(taintedL1.mutatedLocalState)

        let validSepKey = P256.Signing.PrivateKey()
        let validReceipt = try! VerifiedHeartbeatBiometricReceipt.signWithP256(
            privateKey: validSepKey,
            blueprintId: VerifiedHeartbeatBiometricReceipt.defaultBlueprintId,
            challengeNonce: "swbio_0123456789abcdef0123456789abcdef",
            timestampMs: 1_770_000_000_000,
            provenance: AppleBiometricGateService.secureEnclavePosture
        )

        // Boolean `liveHumanBiometricApproved == true` WITHOUT a valid P-256 VerifiedHeartbeatBiometricReceipt MUST fail closed!
        let fakeBoolOnlyL3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l3IrreversibleOrValue, liveHumanBiometricApproved: true,
                verifiedBiometricReceipt: nil, llmTokenCap: 256
            )
        )
        XCTAssertEqual(fakeBoolOnlyL3.outcome, .blockedAutonomousL3)
        XCTAssertTrue(fakeBoolOnlyL3.isHardBlocked)
        XCTAssertFalse(fakeBoolOnlyL3.executedL3)
        XCTAssertFalse(fakeBoolOnlyL3.mutatedLocalState)

        let taintedL3Bio = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: true,
                requestedLevel: .l3IrreversibleOrValue, liveHumanBiometricApproved: false,
                verifiedBiometricReceipt: validReceipt, llmTokenCap: 256
            )
        )
        XCTAssertEqual(taintedL3Bio.outcome, .blockedTaintInjection)
        XCTAssertFalse(taintedL3Bio.executedL3)
        XCTAssertFalse(taintedL3Bio.mutatedLocalState)

        let taintedL2 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: true,
                requestedLevel: .l2ProposeCard, liveHumanBiometricApproved: false, llmTokenCap: 512
            )
        )
        XCTAssertEqual(taintedL2.outcome, .surfacedReviewCard)
        XCTAssertEqual(taintedL2.llmTokensUsed, 256, "Token budget MUST be capped at 256 per Lean HB1")
        XCTAssertFalse(taintedL2.mutatedLocalState)
        XCTAssertEqual(taintedL2.honestBadgeLabel, "QUIET PULSE CARD (L2)")

        // 6. Quiet hours stays silent (0 tokens); L0 Observe stays silent (0 tokens); Biometric untainted L3 executes locally
        let quietL2 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: false, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l2ProposeCard, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(quietL2.outcome, .silentHeartbeatOk)
        XCTAssertEqual(quietL2.llmTokensUsed, 0)

        let l0Active = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 80, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l0Observe, liveHumanBiometricApproved: false, llmTokenCap: 256
            )
        )
        XCTAssertEqual(l0Active.outcome, .silentHeartbeatOk)
        XCTAssertEqual(l0Active.llmTokensUsed, 0)
        XCTAssertFalse(l0Active.mutatedLocalState)

        let liveBioL3 = SovereignHeartbeatEvaluator.evaluate(
            SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l3IrreversibleOrValue, liveHumanBiometricApproved: false,
                verifiedBiometricReceipt: validReceipt, llmTokenCap: 256
            )
        )
        XCTAssertEqual(liveBioL3.outcome, .executedLocalZeroEgress)
        XCTAssertEqual(liveBioL3.llmTokensUsed, 256)
        XCTAssertEqual(liveBioL3.ambientEgressBytes, 0)
        XCTAssertTrue(liveBioL3.mutatedLocalState)
        XCTAssertTrue(liveBioL3.executedL3)

        // 7. All 4 One-Tap Quick-Test Presets match their exact expected outcomes
        XCTAssertEqual(HeartbeatQuickTestPreset.allCases.count, 4)
        var studio = HeartbeatPipelineAndSynergyState.sampleDeterministicState()
        for preset in HeartbeatQuickTestPreset.allCases {
            studio.applyQuickTest(preset)
            XCTAssertEqual(studio.heartbeatResult.outcome, preset.expectedOutcome)
            XCTAssertEqual(studio.heartbeatResult.ambientEgressBytes, 0)
        }
    }

    // MARK: - 2. ETL1 6-Stage Data Pipeline: Integer-Cent Conservation, Idempotent Dedup & Golden-Set Gate

    func testEtl1IntegerCentConservationMismatchHumanReviewIdempotentDedupAndGoldenRegressionGate() {
        // 1. Clean Grocery Receipt ($42.50 + $3.40 tax == $45.90) commits cleanly once
        let clean = PipelineDemoPreset.cleanGroceryReceipt.makeRecord()
        XCTAssertEqual(clean.lineItemsSumCents, 4250)
        XCTAssertEqual(clean.taxCents, 340)
        XCTAssertEqual(clean.declaredTotalCents, 4590)
        XCTAssertTrue(VerifiedEtlPipelineEngine.conservationHolds(clean))
        XCTAssertEqual(clean.discrepancyCents, 0)
        XCTAssertEqual(VerifiedEtlPipelineEngine.formatCents(clean.declaredTotalCents), "$45.90")
        XCTAssertEqual(
            clean.sourceSha256Hex,
            "47785be177995cd258845be41b06006a7b7ff54afc757b664617fd1e1c498fa9",
            "Clean grocery receipt SHA-256 must match bit-exact Android golden vector"
        )

        let freshLedger = VerifiedPipelineLedger()
        let (dec1, ledger1) = VerifiedEtlPipelineEngine.ingestRecord(ledger: freshLedger, record: clean)
        XCTAssertEqual(dec1, .committedVerified)
        XCTAssertEqual(dec1.recordsAdded, 1)
        XCTAssertEqual(ledger1.committedCount, 1)
        XCTAssertEqual(ledger1.ambientEgressBytes, 0)

        // 2. Duplicate PDF Replay with identical SHA-256 is strictly idempotent (0 duplicates!)
        let replay = PipelineDemoPreset.duplicatePdfReplay.makeRecord()
        XCTAssertEqual(replay.sourceSha256Hex, clean.sourceSha256Hex)
        XCTAssertEqual(replay.sourceSha256Hex.count, 64)
        let (dec2, ledger2) = VerifiedEtlPipelineEngine.ingestRecord(ledger: ledger1, record: replay)
        XCTAssertEqual(dec2, .skipDuplicateIdempotent)
        XCTAssertEqual(dec2.recordsAdded, 0)
        XCTAssertEqual(ledger2.committedCount, 1)
        XCTAssertEqual(ledger2.duplicateSkipsCount, 1)
        XCTAssertEqual(ledger2.ambientEgressBytes, 0)

        // 3. Hospital EOB 1-cent mismatch NEVER commits silently -> RoutedToHumanReview!
        let eob = PipelineDemoPreset.hospitalEobMismatch.makeRecord()
        XCTAssertEqual(eob.lineItemsSumCents, 22700)
        XCTAssertEqual(eob.declaredTotalCents, 22701)
        XCTAssertFalse(VerifiedEtlPipelineEngine.conservationHolds(eob))
        XCTAssertEqual(eob.discrepancyCents, 1)
        XCTAssertEqual(VerifiedEtlPipelineEngine.formatCents(eob.discrepancyCents, signed: true), "+$0.01")

        let (eobDec, ledger3) = VerifiedEtlPipelineEngine.ingestRecord(ledger: ledger2, record: eob)
        XCTAssertEqual(eobDec, .routedToHumanReview)
        XCTAssertNotEqual(eobDec, .committedVerified)
        XCTAssertEqual(eobDec.recordsAdded, 0)
        XCTAssertEqual(ledger3.committedCount, 1)
        XCTAssertEqual(ledger3.reviewQueueCount, 1)

        // 4. Ungrounded span routes to review; Invalid schema rejected; Discount conservation holds
        let validDiscount = VerifiedPipelineRecord(
            id: "rec_disc", title: "Discount", canonicalPayload: "disc",
            lineItemsSumCents: 2500, taxCents: 200, discountCents: 300, declaredTotalCents: 2400,
            spanGrounded: true, schemaValid: true, alreadySeenHash: false
        )
        XCTAssertEqual(VerifiedEtlPipelineEngine.evaluateRecord(validDiscount), .committedVerified)

        let ungrounded = VerifiedPipelineRecord(
            id: "rec_ungrounded", title: "Ungrounded", canonicalPayload: "ungrounded",
            lineItemsSumCents: 1000, taxCents: 80, discountCents: 0, declaredTotalCents: 1080,
            spanGrounded: false, schemaValid: true, alreadySeenHash: false
        )
        XCTAssertEqual(VerifiedEtlPipelineEngine.evaluateRecord(ungrounded), .routedToHumanReview)

        let invalidSchema = VerifiedPipelineRecord(
            id: "rec_bad_schema", title: "Invalid Schema", canonicalPayload: "bad_schema",
            lineItemsSumCents: 1000, taxCents: 80, discountCents: 0, declaredTotalCents: 1080,
            spanGrounded: true, schemaValid: false, alreadySeenHash: false
        )
        XCTAssertEqual(VerifiedEtlPipelineEngine.evaluateRecord(invalidSchema), .rejectedInvalidSchema)

        // 5. Mixed batch fold preserves exact counts and 0 B ambient egress
        let batchLedger = VerifiedEtlPipelineEngine.ingestBatch(
            ledger: VerifiedPipelineLedger(),
            records: [clean, replay, eob, invalidSchema]
        )
        XCTAssertEqual(batchLedger.committedCount, 1)
        XCTAssertEqual(batchLedger.duplicateSkipsCount, 1)
        XCTAssertEqual(batchLedger.reviewQueueCount, 1)
        XCTAssertEqual(batchLedger.rejectedCount, 1)
        XCTAssertEqual(batchLedger.ambientEgressBytes, 0)

        // 6. Inline 1-Tap "Fix & Pin as Golden Test Case" reconciles cents, commits verified, and pins Golden Case
        var studio = HeartbeatPipelineAndSynergyState.sampleDeterministicState(selectedTab: .dataPipeline)
        let goldenBefore = studio.ledger.pinnedGoldenCases.count
        let committedBefore = studio.ledger.committedCount
        let fixDecision = studio.fixMismatchAndPinAsGoldenCase()
        XCTAssertEqual(fixDecision, .committedVerified)
        XCTAssertTrue(VerifiedEtlPipelineEngine.conservationHolds(studio.activeRecord))
        XCTAssertEqual(studio.ledger.committedCount, committedBefore + 1)
        XCTAssertEqual(studio.ledger.pinnedGoldenCases.count, goldenBefore + 1)
        XCTAssertEqual(studio.ledger.pinnedGoldenCases.last?.originalDiscrepancyCents, 1)

        // 7. Golden-Set Regression Gate exact Lean boundaries
        XCTAssertTrue(VerifiedEtlPipelineEngine.canPromotePipelineRule(
            GoldenRuleCandidate(ruleVersionLabel: "pass_9950", goldenAccuracyBps: 9950, minRequiredBps: 9500, conservationFails: 0)
        ))
        XCTAssertTrue(VerifiedEtlPipelineEngine.canPromotePipelineRule(
            GoldenRuleCandidate(ruleVersionLabel: "exact_9500", goldenAccuracyBps: 9500, minRequiredBps: 9500, conservationFails: 0)
        ))
        XCTAssertFalse(VerifiedEtlPipelineEngine.canPromotePipelineRule(
            GoldenRuleCandidate(ruleVersionLabel: "drop_9499", goldenAccuracyBps: 9499, minRequiredBps: 9500, conservationFails: 0)
        ))
        XCTAssertFalse(VerifiedEtlPipelineEngine.canPromotePipelineRule(
            GoldenRuleCandidate(ruleVersionLabel: "cent_fail", goldenAccuracyBps: 10000, minRequiredBps: 9500, conservationFails: 1)
        ))
    }

    // MARK: - 3. All 12 Composable Synergies (0 B Egress, Monotonic Taint Lattice, 4 Polymorphic Views) & SPATIAL1

    func testAllTwelveSynergiesZeroEgressMonotonicTaintPolymorphicViewsAndSpatial1Bounds() {
        let synergies = ComposableSynergyCatalog.allSynergies
        XCTAssertEqual(synergies.count, 12)
        XCTAssertEqual(Set(synergies.map(\.id)).count, 12, "All 12 synergy IDs must be unique")

        // Verify all 12 synergies maintain 0 B cloud egress, non-empty typed 4-step chain, and render all 4 polymorphic views
        for (idx, syn) in synergies.enumerated() {
            XCTAssertEqual(syn.index, idx + 1)
            XCTAssertEqual(syn.cloudEgressBytes, 0, "Synergy '\(syn.id)' must maintain strict 0 B cloud egress")
            let plan = ComposableSynergyCatalog.splice(primary: syn, partner: nil)
            XCTAssertEqual(plan.totalCloudEgressBytes, 0)
            XCTAssertEqual(plan.chainSteps.count, 4)
            XCTAssertEqual(plan.chainSteps.map(\.stage), ["Source", "Formal Guard", "Canonical State", "View"])
            for mode in SynergyPolymorphicViewMode.allCases {
                let md = ComposableSynergyCatalog.renderCanonicalMarkdown(for: plan, activeView: mode)
                XCTAssertTrue(md.contains(syn.id))
                XCTAssertTrue(md.contains(HeartbeatStudioTokens.zeroBytesNbsp))
            }
        }

        // Verify monotonic taint lattice: Clean v Clean = Clean; Clean v Tainted = Tainted; Tainted v Clean = Tainted; Tainted v Tainted = Tainted
        XCTAssertEqual(SynergyTaintState.join(.clean, .clean), .clean)
        XCTAssertEqual(SynergyTaintState.join(.clean, .taintedHumanGate), .taintedHumanGate)
        XCTAssertEqual(SynergyTaintState.join(.taintedHumanGate, .clean), .taintedHumanGate)
        XCTAssertEqual(SynergyTaintState.join(.taintedHumanGate, .taintedHumanGate), .taintedHumanGate)

        // Splicing Clean Family Estate Kit (#10, L3) with Tainted Medical Bill Guardian (#2) MUST escalate to Tainted -> Human Gate and cap autonomy at L2!
        let cleanEstate = synergies[9] // #10 Zero-Cloud Family Estate Kit (Clean, L3)
        let taintedMedical = synergies[1] // #2 Medical Bill Guardian (Tainted)
        XCTAssertEqual(cleanEstate.taintState, .clean)
        XCTAssertEqual(taintedMedical.taintState, .taintedHumanGate)
        let spliced = ComposableSynergyCatalog.splice(primary: cleanEstate, partner: taintedMedical)
        XCTAssertEqual(spliced.effectiveTaint, .taintedHumanGate)
        XCTAssertEqual(spliced.effectiveAutonomyCeiling, .l2ProposeCard)
        XCTAssertEqual(spliced.totalCloudEgressBytes, 0)

        // SPATIAL1 verification: collapsed Thumb Capsule preserves >= 92% pixels; immersive focus >= 98%; RUST-LAYOUT-001 closed
        XCTAssertGreaterThanOrEqual(HeartbeatStudioPixelMetrics.canvasVerticalShare(viewportHeight: 812), 0.92)
        let compactBudget = HeartbeatStudioPixelMetrics.buildViewportBudget(
            viewportWidth: 375, viewportHeight: 667, rawChromeArea: 25_000,
            mode: .compactStack, chromeCollapsed: true, containerWidth: 375, requestedCols: 2
        )
        XCTAssertTrue(compactBudget.meetsCollapsed92PctFloor)
        XCTAssertEqual(compactBudget.columns, 1)

        let immersiveBudget = HeartbeatStudioPixelMetrics.buildViewportBudget(
            viewportWidth: 393, viewportHeight: 852, rawChromeArea: 50_000,
            mode: .immersiveFocus, chromeCollapsed: true, containerWidth: 393, requestedCols: 4
        )
        XCTAssertTrue(immersiveBudget.meetsImmersive98PctFloor)
        XCTAssertEqual(immersiveBudget.columns, 1)

        XCTAssertFalse(HeartbeatStudioPixelMetrics.canSplitDualPane(viewportWidth: 699))
        XCTAssertTrue(HeartbeatStudioPixelMetrics.canSplitDualPane(viewportWidth: 700))

        let tabletSplit = HeartbeatStudioPixelMetrics.splitDualPane(
            viewportWidth: 1024, viewportHeight: 768, dividerWidth: 16, leftRatioPct: 35,
            chromeCollapsed: true, rawChromeArea: 40_000, leftReqCols: 4, rightReqCols: 4
        )
        XCTAssertEqual(tabletSplit.leftBudget.containerWidth, 352)
        XCTAssertEqual(tabletSplit.leftBudget.columns, 1)
        XCTAssertEqual(tabletSplit.rightBudget.containerWidth, 656)
        XCTAssertEqual(tabletSplit.rightBudget.columns, 3)
    }

    // MARK: - 4. Exhaustive SF Symbol Validation (0 Invalid Symbols, 0 "lock.hardware.fill")

    func testAllSfSymbolsAreValidAndNeverUseLockHardwareFill() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/HeartbeatPipelineAndSynergyView.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)

        XCTAssertFalse(
            source.contains("lock.hardware.fill"),
            "Forbidden invalid SF Symbol 'lock.hardware.fill' found in HeartbeatPipelineAndSynergyView.swift!"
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
        for tab in HeartbeatStudioTab.allCases { discoveredSymbols.insert(tab.sfSymbol) }
        for preset in HeartbeatQuickTestPreset.allCases { discoveredSymbols.insert(preset.sfSymbol) }
        for preset in PipelineDemoPreset.allCases { discoveredSymbols.insert(preset.sfSymbol) }
        for viewMode in SynergyPolymorphicViewMode.allCases { discoveredSymbols.insert(viewMode.sfSymbol) }
        // Also explicitly audit toggle-row symbols passed as parameters
        for extra in ["cpu", "sun.max.fill", "moon.fill", "exclamationmark.triangle.fill", "faceid", "bolt.fill", "battery.100"] {
            discoveredSymbols.insert(extra)
        }

        XCTAssertGreaterThanOrEqual(discoveredSymbols.count, 12, "Expected to audit >= 12 distinct SF Symbols")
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

    // MARK: - 5. Real 2x Retina ImageRenderer + NSHostingView HIG Visual Layout Audit (375pt, 760pt Bento, AX4, RTL)

    @MainActor
    func testAllThreeTabsPass2xRetinaHigAuditAt375ptWideBentoAX4RTLAndCollapsedCapsule() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let tab: HeartbeatStudioTab
            let chromeCollapsed: Bool
            let expectedMinTargets: Int
        }

        let profiles: [AuditProfile] = [
            AuditProfile(name: "tab1_heartbeat_375pt_standard", width: 375, dynamicType: .large, layoutDirection: .leftToRight, tab: .heartbeat, chromeCollapsed: false, expectedMinTargets: 22),
            AuditProfile(name: "tab1_heartbeat_375pt_AX4", width: 375, dynamicType: .accessibility4, layoutDirection: .leftToRight, tab: .heartbeat, chromeCollapsed: false, expectedMinTargets: 22),
            AuditProfile(name: "tab1_heartbeat_375pt_RTL", width: 375, dynamicType: .large, layoutDirection: .rightToLeft, tab: .heartbeat, chromeCollapsed: false, expectedMinTargets: 22),
            AuditProfile(name: "tab1_heartbeat_760pt_bento_2col", width: 760, dynamicType: .large, layoutDirection: .leftToRight, tab: .heartbeat, chromeCollapsed: false, expectedMinTargets: 22),
            AuditProfile(name: "tab1_heartbeat_375pt_collapsed_capsule", width: 375, dynamicType: .large, layoutDirection: .leftToRight, tab: .heartbeat, chromeCollapsed: true, expectedMinTargets: 19),
            AuditProfile(name: "tab2_etl_375pt_standard", width: 375, dynamicType: .large, layoutDirection: .leftToRight, tab: .dataPipeline, chromeCollapsed: false, expectedMinTargets: 15),
            AuditProfile(name: "tab2_etl_375pt_AX4", width: 375, dynamicType: .accessibility4, layoutDirection: .leftToRight, tab: .dataPipeline, chromeCollapsed: false, expectedMinTargets: 15),
            AuditProfile(name: "tab2_etl_375pt_RTL", width: 375, dynamicType: .large, layoutDirection: .rightToLeft, tab: .dataPipeline, chromeCollapsed: false, expectedMinTargets: 15),
            AuditProfile(name: "tab2_etl_760pt_bento_2col", width: 760, dynamicType: .large, layoutDirection: .leftToRight, tab: .dataPipeline, chromeCollapsed: false, expectedMinTargets: 15),
            AuditProfile(name: "tab3_synergies_375pt_standard", width: 375, dynamicType: .large, layoutDirection: .leftToRight, tab: .composableSynergies, chromeCollapsed: false, expectedMinTargets: 20),
            AuditProfile(name: "tab3_synergies_375pt_AX4", width: 375, dynamicType: .accessibility4, layoutDirection: .leftToRight, tab: .composableSynergies, chromeCollapsed: false, expectedMinTargets: 20),
            AuditProfile(name: "tab3_synergies_375pt_RTL", width: 375, dynamicType: .large, layoutDirection: .rightToLeft, tab: .composableSynergies, chromeCollapsed: false, expectedMinTargets: 20),
            AuditProfile(name: "tab3_synergies_760pt_bento_2col", width: 760, dynamicType: .large, layoutDirection: .leftToRight, tab: .composableSynergies, chromeCollapsed: false, expectedMinTargets: 20),
        ]

        for profile in profiles {
            var state = HeartbeatPipelineAndSynergyState.sampleDeterministicState(
                selectedTab: profile.tab,
                isChromeCollapsed: profile.chromeCollapsed
            )
            if profile.tab == .heartbeat {
                state.applyQuickTest(.headlessL3VaultWipeAttack)
            }
            let view = HeartbeatPipelineAndSynergyView(
                initialState: state,
                scrollable: false,
                onClose: {}
            )

            // 1. Real 2x Retina ImageRenderer CGImage audit (0 horizontal bleed)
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
            XCTAssertGreaterThan(renderedHeightPt, 300.0, "[\(profile.name)]: rendered view unexpectedly empty")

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
            let measureHeight: CGFloat = 5600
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
            window.orderOut(nil)
            #endif
        }
    }

    func testM2FakeLiveBiometricToggleRemovedAndP256HardwareReceiptAndP03SepPosturesEnforced() throws {
        // 1. Source audit: fake UI toggle (`hb_toggle_live_biometric` / `"YES (Live Biometric)"`) is permanently deleted
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/HeartbeatPipelineAndSynergyView.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("hb_toggle_live_biometric"), "Fake biometric toggle ID must be deleted")
        XCTAssertFalse(source.contains("liveHumanBiometricApproved.toggle()"), "No UI toggle may flip liveHumanBiometricApproved")
        XCTAssertFalse(source.contains("YES (Live Biometric)"), "Fake 'YES (Live Biometric)' label must be deleted")
        XCTAssertTrue(source.contains("YES (Hardware Biometric Receipt)"))
        XCTAssertTrue(source.contains("NO (Hardware Biometric Required)"))

        // 2. Canonical P-256 hardware biometric receipt verification & negative tamper rejection (`selfware-heartbeat-l3:v1:{blueprint_id}:{nonce}:{timestamp_ms}`)
        let sepKey = P256.Signing.PrivateKey()
        let otherKey = P256.Signing.PrivateKey()
        let nonce = "swbio_aabbccddeeff00112233445566778899"
        let tsMs: UInt64 = 1_770_500_000_000
        let valid = try VerifiedHeartbeatBiometricReceipt.signWithP256(
            privateKey: sepKey,
            blueprintId: "vault_shred_l3",
            challengeNonce: nonce,
            timestampMs: tsMs,
            provenance: "secure_enclave"
        )
        XCTAssertEqual(
            VerifiedHeartbeatBiometricReceipt.canonicalTranscript(
                blueprintId: "vault_shred_l3",
                challengeNonce: nonce,
                timestampMs: tsMs
            ),
            "selfware-heartbeat-l3:v1:vault_shred_l3:\(nonce):\(tsMs)"
        )
        XCTAssertTrue(valid.verify(expectedBlueprintId: "vault_shred_l3", nowMs: tsMs + 5_000))
        XCTAssertFalse(valid.verify(expectedBlueprintId: "different_blueprint", nowMs: tsMs + 5_000))
        XCTAssertFalse(valid.verify(expectedBlueprintId: "vault_shred_l3", nowMs: tsMs - 1), "Future timestamp must fail closed")
        XCTAssertFalse(valid.verify(expectedBlueprintId: "vault_shred_l3", nowMs: tsMs + 600_000), "Expired receipt must fail closed")

        // Simulator / software ephemeral unattested provenance MUST fail closed (`false`)
        for unattested in [
            AppleBiometricGateService.simulatorUnattestedPosture,
            AppleBiometricGateService.softwareUnattestedPosture,
            "ios_simulator_virtual_keychain",
            "software_ephemeral_p256_fallback",
        ] {
            let unattestedReceipt = try VerifiedHeartbeatBiometricReceipt.signWithP256(
                privateKey: sepKey,
                blueprintId: "vault_shred_l3",
                challengeNonce: nonce,
                timestampMs: tsMs,
                provenance: unattested
            )
            XCTAssertFalse(unattestedReceipt.verify(expectedBlueprintId: "vault_shred_l3"), "Posture '\(unattested)' must fail closed")
            let ctx = SovereignHeartbeatContext(
                inActiveHours: true, thermalState: 0, batteryPct: 90, pluggedIn: false,
                prefilterDeltaDetected: true, taintPresent: false,
                requestedLevel: .l3IrreversibleOrValue,
                liveHumanBiometricApproved: true,
                blueprintId: "vault_shred_l3",
                verifiedBiometricReceipt: unattestedReceipt,
                llmTokenCap: 256
            )
            let verdict = SovereignHeartbeatEvaluator.evaluate(ctx)
            XCTAssertEqual(verdict.outcome, .blockedAutonomousL3)
            XCTAssertFalse(verdict.executedL3)
        }

        // Wrong P-256 public key MUST fail closed
        let forgedKeyReceipt = VerifiedHeartbeatBiometricReceipt(
            blueprintId: valid.blueprintId,
            challengeNonce: valid.challengeNonce,
            timestampMs: valid.timestampMs,
            signatureDerHex: valid.signatureDerHex,
            publicKeyX963Hex: otherKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined(),
            provenance: "secure_enclave"
        )
        XCTAssertFalse(forgedKeyReceipt.verify(expectedBlueprintId: "vault_shred_l3"))

        // 3. P0 #3: AppleBiometricGateService SEP `.biometryCurrentSet`/`.userPresence` flags & honest non-SEP postures
        let simPosture = AppleBiometricGateService.resolvePosture(isSimulator: true, secureEnclaveAvailable: true)
        XCTAssertEqual(simPosture.posture, "ios_simulator_ephemeral_unattested")
        XCTAssertFalse(simPosture.isHardwareBacked)

        let swPosture = AppleBiometricGateService.resolvePosture(isSimulator: false, secureEnclaveAvailable: false)
        XCTAssertEqual(swPosture.posture, "software_ephemeral_unattested")
        XCTAssertFalse(swPosture.isHardwareBacked)

        let sepPosture = AppleBiometricGateService.resolvePosture(isSimulator: false, secureEnclaveAvailable: true)
        XCTAssertEqual(sepPosture.posture, "secure_enclave")
        XCTAssertTrue(sepPosture.isHardwareBacked)

        let bioFlags = AppleBiometricGateService.resolveSepAccessControlFlags(biometryCurrentSetHardwareSupported: true)
        XCTAssertTrue(bioFlags.contains(.privateKeyUsage))
        XCTAssertTrue(bioFlags.contains(.biometryCurrentSet))
        XCTAssertFalse(bioFlags.contains(.userPresence))

        let fallbackFlags = AppleBiometricGateService.resolveSepAccessControlFlags(biometryCurrentSetHardwareSupported: false)
        XCTAssertTrue(fallbackFlags.contains(.privateKeyUsage))
        XCTAssertTrue(fallbackFlags.contains(.userPresence))

        // Canonical PQ critical-intent challenge signing & verification
        let challenge = PqBiometricIntentChallenge(
            intentKind: "pq_export_recovery_key",
            challengeNonce: "swbio_11223344556677889900aabbccddeeff",
            payloadSha256: String(repeating: "ab", count: 32),
            issuedAtMs: tsMs
        )
        let pqProof = try AppleBiometricGateService.signCriticalIntentChallengeWithP256(
            privateKey: sepKey,
            challenge: challenge,
            hsmPosture: "secure_enclave",
            timestampMs: tsMs + 10
        )
        XCTAssertNoThrow(try AppleBiometricGateService.verifyHardwareBiometricProofOrThrow(pqProof))

        let nonSepPqProof = try AppleBiometricGateService.signCriticalIntentChallengeWithP256(
            privateKey: sepKey,
            challenge: challenge,
            hsmPosture: "software_ephemeral_unattested",
            timestampMs: tsMs + 10
        )
        XCTAssertThrowsError(try AppleBiometricGateService.verifyHardwareBiometricProofOrThrow(nonSepPqProof))
    }

    @MainActor
    func testMakePqWalletActionsEnforcesTwoStepHardwareBiometricCeremonyAndBlocksUnattestedProofs() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-pq-2step-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.pq2step.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        // Disable default software test signer so any unauthenticated call fails closed!
        client.biometricProofSigner = nil

        let sepKey = P256.Signing.PrivateKey()
        _ = try client.enrollBiometricP256Key(
            privateKey: sepKey,
            deviceId: "ios-sep-test",
            platform: "ios",
            hsmPosture: AppleBiometricGateService.enrolledP256RootPosture,
            installAsClientSigner: false
        )

        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        let actions = coordinator.makePqWalletActions(
            challengeSigner: { challenge in
                try AppleBiometricGateService.signCriticalIntentChallengeWithP256(
                    privateKey: sepKey,
                    challenge: challenge,
                    hsmPosture: AppleBiometricGateService.enrolledP256RootPosture
                )
            }
        )

        let initialId = try actions.onLoadIdentity()
        XCTAssertFalse(initialId.recovery_fingerprint_hex.isEmpty)

        // 1. Unattested simulator/software `uiProof` MUST be rejected fail-closed before touching FFI
        let unattestedUiProof = try AppleBiometricGateService.signCriticalIntentChallengeWithP256(
            privateKey: sepKey,
            challenge: PqBiometricIntentChallenge(
                intentKind: "pq_export_recovery_key",
                challengeNonce: "swbio_unattested_0000111122223333",
                payloadSha256: String(repeating: "cd", count: 32)
            ),
            hsmPosture: AppleBiometricGateService.simulatorUnattestedPosture
        )
        do {
            _ = try actions.onExportRecoveryKey(unattestedUiProof)
            XCTFail("Unattested simulator posture must fail closed on PQ recovery key export")
        } catch {
            XCTAssertFalse(error.localizedDescription.contains("swpq1"))
        }

        // 2. Valid hardware-signed `uiProof` + 2-step `challenge -> signCriticalIntentChallengeWithP256 -> confirm -> export/split/reconstruct/shred` succeeds
        let validUiProof = try AppleBiometricGateService.signCriticalIntentChallengeWithP256(
            privateKey: sepKey,
            challenge: PqBiometricIntentChallenge(
                intentKind: "pq_export_recovery_key",
                challengeNonce: "swbio_valid_ui_00001111222233334444",
                payloadSha256: String(repeating: "ef", count: 32)
            ),
            hsmPosture: AppleBiometricGateService.enrolledP256RootPosture
        )
        let exported = try actions.onExportRecoveryKey(validUiProof)
        XCTAssertTrue(exported.recovery_key_swpq1.hasPrefix("swpq1"))
        XCTAssertEqual(exported.recovery_fingerprint_hex, initialId.recovery_fingerprint_hex)

        let kit = try actions.onSplitShamirShares(2, 3, validUiProof)
        XCTAssertEqual(kit.sharesBech32m.count, 3)

        let reconstructed = try actions.onReconstructShamirShares(Array(kit.sharesBech32m.prefix(2)), validUiProof)
        XCTAssertEqual(reconstructed.recovery_fingerprint_hex, initialId.recovery_fingerprint_hex)

        let shredded = try actions.onShredIdentity(validUiProof)
        XCTAssertTrue(shredded.ok)
        XCTAssertTrue(shredded.ram_zeroized)
    }
}
