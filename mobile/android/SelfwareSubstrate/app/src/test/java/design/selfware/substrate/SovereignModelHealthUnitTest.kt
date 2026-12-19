package design.selfware.substrate

import design.selfware.substrate.ui.CircuitBreakerCategory
import design.selfware.substrate.ui.CircuitBreakerEvent
import design.selfware.substrate.ui.CircuitBreakerOutcome
import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.LoopedDepthTelemetry
import design.selfware.substrate.ui.ModelDoctorAxis
import design.selfware.substrate.ui.ModelDoctorAxisResult
import design.selfware.substrate.ui.ModelDoctorAxisStatus
import design.selfware.substrate.ui.ModelDoctorLiveRuntimeProbe
import design.selfware.substrate.ui.ModelHealthAction
import design.selfware.substrate.ui.SovereignModelDoctorReport
import design.selfware.substrate.ui.SovereignModelTrustBadge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SovereignModelHealthUnitTest {
    @Test
    fun allFiveBadgesAndTenAxesHaveDistinctWireIdsAndStrictGreenOnlyFlag() {
        assertEquals(5, SovereignModelTrustBadge.entries.size)
        val badgeWires = SovereignModelTrustBadge.entries.map { it.wireId }.toSet()
        assertEquals(
            setOf(
                "verified_full_auto",
                "sandboxed_draft_only",
                "loop_clamped",
                "degraded_fallback",
                "quarantined_blocked"
            ),
            badgeWires
        )

        for (badge in SovereignModelTrustBadge.entries) {
            assertEquals(badge, SovereignModelTrustBadge.fromWireId(badge.wireId.uppercase()))
            assertEquals(badge == SovereignModelTrustBadge.VERIFIED_FULL_AUTO, badge.isGreenVerified)
            assertEquals(badge == SovereignModelTrustBadge.QUARANTINED_BLOCKED, badge.isExecutionBlocked)
            assertTrue(badge.displayName.isNotBlank())
            assertTrue(badge.statusDescription.isNotBlank())
            assertTrue(badge.accessibilitySummary.isNotBlank())
        }
        assertNull(SovereignModelTrustBadge.fromWireId("unknown_badge"))

        assertEquals(10, ModelDoctorAxis.entries.size)
        assertEquals(10, ModelDoctorAxis.entries.map { it.wireId }.toSet().size)
        assertEquals(6, ModelDoctorAxis.entries.count { it.isCriticalSecurityAxis })

        assertEquals(4, ModelHealthAction.entries.size)
        assertEquals(
            setOf(
                "Keep in Warden Sandbox",
                "Clamp Loops (L<=2)",
                "Switch to Verified Model",
                "Run 15s Model Doctor"
            ),
            ModelHealthAction.entries.map { it.buttonTitle }.toSet()
        )
        assertEquals(4, ModelHealthAction.entries.map { it.testTagId }.toSet().size)
    }

    @Test
    fun honestBadgeInvariantForbidsGreenVerifiedIfAnySingleAxisFailsOrIsUnchecked() {
        val baseAxes = ModelDoctorAxis.entries.map { axis ->
            ModelDoctorAxisResult(
                axis = axis,
                status = ModelDoctorAxisStatus.PASSED,
                metricTag = "VERIFIED",
                summary = "Live probe verified ${axis.wireId}"
            )
        }
        val cleanLoop = SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry

        // Without hasLiveProbeReceipt == true, even 10/10 PASSED axes NEVER derive VERIFIED_FULL_AUTO!
        assertEquals(
            SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = false
            )
        )
        assertEquals(
            SovereignModelTrustBadge.VERIFIED_FULL_AUTO,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = true
            )
        )

        val nonPassing = listOf(
            ModelDoctorAxisStatus.FAILED,
            ModelDoctorAxisStatus.UNCHECKED,
            ModelDoctorAxisStatus.DEGRADED,
            ModelDoctorAxisStatus.SANDBOXED,
            ModelDoctorAxisStatus.CLAMPED
        )
        for (axis in ModelDoctorAxis.entries) {
            for (badStatus in nonPassing) {
                val mutated = baseAxes.map { item ->
                    if (item.axis == axis) {
                        ModelDoctorAxisResult(
                            axis = axis,
                            status = badStatus,
                            metricTag = "MUTATED",
                            summary = "Injected ${badStatus.wireId} on ${axis.wireId}"
                        )
                    } else {
                        item
                    }
                }
                val derived = SovereignModelTrustBadge.derive(
                    axisResults = mutated,
                    loopTelemetry = cleanLoop,
                    hasLiveProbeReceipt = true
                )
                assertNotEquals(
                    "Honest invariant violated: ${axis.wireId}=${badStatus.wireId} rendered VERIFIED_FULL_AUTO!",
                    SovereignModelTrustBadge.VERIFIED_FULL_AUTO,
                    derived
                )
                assertFalse(derived.isGreenVerified)

                when {
                    badStatus == ModelDoctorAxisStatus.FAILED && axis.isCriticalSecurityAxis ->
                        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, derived)
                    badStatus == ModelDoctorAxisStatus.UNCHECKED ->
                        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, derived)
                    badStatus == ModelDoctorAxisStatus.DEGRADED ->
                        assertEquals(SovereignModelTrustBadge.DEGRADED_FALLBACK, derived)
                    badStatus == ModelDoctorAxisStatus.CLAMPED ->
                        assertEquals(SovereignModelTrustBadge.LOOP_CLAMPED, derived)
                }
            }
        }

        // Omitting ANY 1 of the 10 axes fills it as UNCHECKED -> NEVER green Verified
        for (omittedAxis in ModelDoctorAxis.entries) {
            val partial = baseAxes.filter { it.axis != omittedAxis }
            assertEquals(9, partial.size)
            val derived = SovereignModelTrustBadge.derive(
                axisResults = partial,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = true
            )
            assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, derived)
            assertFalse(derived.isGreenVerified)
        }

        // Duplicate conflicting axis keeps worst status conservatively
        val conflicting = baseAxes + ModelDoctorAxisResult(
            axis = ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK,
            status = ModelDoctorAxisStatus.FAILED,
            metricTag = "LEAK",
            summary = "Duplicate conflicting egress failure"
        )
        assertEquals(
            SovereignModelTrustBadge.QUARANTINED_BLOCKED,
            SovereignModelTrustBadge.derive(
                axisResults = conflicting,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = true
            )
        )

        // Any non-zero WAN egress byte leak forces quarantine even if all axes claim PASS
        val leakedEvent = CircuitBreakerEvent(
            id = "leak_1",
            timestampLabel = "NOW",
            category = CircuitBreakerCategory.CDN_EGRESS_BLOCKED,
            outcome = CircuitBreakerOutcome.INTERCEPTED_CONTAINED,
            title = "Unexpected WAN byte leak",
            detail = "Non-zero WAN egress detected",
            egressBytesLeaked = 64
        )
        assertEquals(
            SovereignModelTrustBadge.QUARANTINED_BLOCKED,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                circuitBreakerLedger = listOf(leakedEvent),
                hasLiveProbeReceipt = true
            )
        )
    }

    @Test
    fun builtInFiveGroundedProfilesDeriveExpectedHonestBadgesAndMetrics() {
        assertEquals(5, SovereignModelDoctorReport.builtInProfiles.size)

        // Rule-2 Approved (P1 #3): Unprobed built-in profiles boot with doctorRunCount == 0,
        // hasLiveProbeReceipt == false, and ZERO hardcoded PASSED axes until a live probe runs.
        val fg = SovereignModelDoctorReport.functionGemma270mV5_1
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, fg.derivedBadge)
        assertFalse(fg.derivedBadge.isGreenVerified)
        assertFalse(fg.hasLiveProbeReceipt)
        assertEquals(0, fg.doctorRunCount)
        assertEquals(0, fg.passedAxisCount)
        assertEquals(0, fg.failedAxisCount)
        assertEquals(10, fg.uncheckedAxisCount)
        assertFalse(fg.isZeroEgressVerified)
        assertTrue(fg.loopTelemetry.satisfiesLt2MobileBounds)

        val ouro = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, ouro.derivedBadge)
        assertFalse(ouro.derivedBadge.isGreenVerified)
        assertEquals(0, ouro.passedAxisCount)
        assertEquals(10, ouro.uncheckedAxisCount)
        assertTrue(ouro.loopTelemetry.isLoopedArchitecture)
        assertTrue(ouro.loopTelemetry.isClamped)
        assertEquals(2, ouro.loopTelemetry.executedLoops)
        assertEquals(48, ouro.loopTelemetry.effectiveLayers)
        assertTrue(ouro.loopTelemetry.residentMiB <= 760)
        assertTrue(ouro.loopTelemetry.satisfiesLt2MobileBounds)

        val omni = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, omni.derivedBadge)
        assertFalse(omni.derivedBadge.isGreenVerified)
        assertEquals(0, omni.passedAxisCount)
        assertEquals(10, omni.uncheckedAxisCount)
        assertTrue(omni.isWardenSandboxForced)

        val lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Q.derivedBadge)
        assertTrue(lfm3Q.derivedBadge.isExecutionBlocked)
        assertEquals(0, lfm3Q.passedAxisCount)
        assertTrue(lfm3Q.failedAxisCount >= 3)

        val qwen4 = SovereignModelDoctorReport.qwen4_35bA3bOffloadLan
        assertEquals(SovereignModelTrustBadge.DEGRADED_FALLBACK, qwen4.derivedBadge)
        assertFalse(qwen4.derivedBadge.isGreenVerified)
        assertTrue(qwen4.isFallbackActive)
        assertEquals(0, qwen4.passedAxisCount)
        assertEquals(10, qwen4.uncheckedAxisCount)

        for (profile in SovereignModelDoctorReport.builtInProfiles) {
            assertEquals(profile, SovereignModelDoctorReport.profileForWireId(profile.profileId))
            assertEquals(10, profile.normalizedAxes.size)
            assertEquals(0, profile.passedAxisCount)
            assertEquals(0, profile.doctorRunCount)
            assertFalse(profile.hasLiveProbeReceipt)
            assertEquals(0, profile.totalEgressBytesLeaked)
        }
    }

    @Test
    fun loopedDepthTelemetryEnforcesLeanLt1Lt2Lt4BoundsAndMonotoneClamp() {
        assertEquals(4, LoopedDepthTelemetry.thermalLoopCap(37.5))
        assertEquals(2, LoopedDepthTelemetry.thermalLoopCap(41.0))
        assertEquals(2, LoopedDepthTelemetry.thermalLoopCap(44.9))
        assertEquals(1, LoopedDepthTelemetry.thermalLoopCap(45.0))
        assertEquals(1, LoopedDepthTelemetry.thermalLoopCap(Double.NaN))

        assertEquals(4, LoopedDepthTelemetry.jetsamLoopCap(1400))
        assertEquals(2, LoopedDepthTelemetry.jetsamLoopCap(1199))
        assertEquals(2, LoopedDepthTelemetry.jetsamLoopCap(850))
        assertEquals(1, LoopedDepthTelemetry.jetsamLoopCap(849))

        val nominal = LoopedDepthTelemetry(
            isLoopedArchitecture = true,
            physicalLayers = 24,
            executedLoops = 9,
            requestedMaxLoops = 8,
            thermalCelsius = 36.0,
            jetsamHeadroomMiB = 2000,
            residentMiB = 760,
            perLoopKvDeltaMiB = 12,
            exitGateBits = 8,
            kvCacheBits = 4
        )
        assertEquals(4, nominal.requestedMaxLoops)
        assertEquals(4, nominal.effectiveMaxLoops)
        assertEquals(4, nominal.executedLoops)
        assertEquals(96, nominal.effectiveLayers)
        assertTrue(nominal.satisfiesLt2MobileBounds)

        val clamped = nominal.clampedToL2()
        assertTrue(clamped.isClamped)
        assertEquals(2, clamped.effectiveMaxLoops)
        assertEquals(2, clamped.executedLoops)
        assertEquals(48, clamped.effectiveLayers)
        assertTrue(clamped.residentMiB <= nominal.residentMiB)
        assertEquals(736, clamped.residentMiB)

        val lowGate = LoopedDepthTelemetry(
            isLoopedArchitecture = true,
            physicalLayers = 24,
            executedLoops = 2,
            requestedMaxLoops = 4,
            thermalCelsius = 36.0,
            jetsamHeadroomMiB = 2000,
            residentMiB = 700,
            exitGateBits = 4,
            kvCacheBits = 4
        )
        assertFalse(lowGate.satisfiesLt2MobileBounds)

        val highKv = LoopedDepthTelemetry(
            isLoopedArchitecture = true,
            physicalLayers = 24,
            executedLoops = 2,
            requestedMaxLoops = 4,
            thermalCelsius = 36.0,
            jetsamHeadroomMiB = 2000,
            residentMiB = 700,
            exitGateBits = 8,
            kvCacheBits = 8
        )
        assertFalse(highKv.satisfiesLt2MobileBounds)

        val overRam = LoopedDepthTelemetry(
            isLoopedArchitecture = true,
            physicalLayers = 24,
            executedLoops = 2,
            requestedMaxLoops = 4,
            thermalCelsius = 36.0,
            jetsamHeadroomMiB = 2000,
            residentMiB = 820,
            exitGateBits = 8,
            kvCacheBits = 4
        )
        assertFalse(overRam.satisfiesLt2MobileBounds)
    }

    @Test
    fun allOneTapContainmentAndFallbackTransitionsAreHonest() {
        val liveProbeWithWeights = ModelDoctorLiveRuntimeProbe(
            deviceProbeSucceeded = true,
            totalRamMiB = 7494,
            availableRamMiB = 3420,
            recommendedKvBits = 4,
            thermalCelsius = 36.4,
            ledgerMeasured = true,
            ledgerDegraded = false,
            cloudBytesSent = 0L,
            airGapHardLock = true,
            installedWeightFilesCount = 1,
            matchingProfileWeightsVerifiedSha256 = true
        )
        val liveProbeNoWeights = liveProbeWithWeights.copy(
            installedWeightFilesCount = 0,
            matchingProfileWeightsVerifiedSha256 = false
        )

        // 1. Live-verified FunctionGemma -> Keep in Warden Sandbox -> Sandboxed, and Clamp Loops -> Loop Clamped
        val fgLiveVerified = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(liveProbeWithWeights)
        assertEquals(SovereignModelTrustBadge.VERIFIED_FULL_AUTO, fgLiveVerified.derivedBadge)
        assertTrue(fgLiveVerified.hasLiveProbeReceipt)
        assertEquals(10, fgLiveVerified.passedAxisCount)

        val fgSandboxed = fgLiveVerified.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, fgSandboxed.derivedBadge)
        assertTrue(fgSandboxed.isWardenSandboxForced)
        assertEquals(fgLiveVerified.circuitBreakerLedger.size + 1, fgSandboxed.circuitBreakerLedger.size)

        val fgSandboxedTwice = fgSandboxed.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX)
        assertEquals(fgSandboxedTwice.circuitBreakerLedger.size, fgSandboxedTwice.circuitBreakerLedger.map { it.id }.toSet().size)

        val fgClamped = fgLiveVerified.applying(ModelHealthAction.CLAMP_LOOPS_L2)
        assertEquals(SovereignModelTrustBadge.LOOP_CLAMPED, fgClamped.derivedBadge)
        assertTrue(fgClamped.loopTelemetry.isClamped)

        // 2. Live-probed Ouro-1.4B with weights -> Loop Clamped -> Keep in Warden Sandbox -> Sandboxed
        val ouroLive = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq.running15sModelDoctor(
            liveProbeWithWeights.copy(thermalCelsius = 42.2, availableRamMiB = 1080)
        )
        assertEquals(SovereignModelTrustBadge.LOOP_CLAMPED, ouroLive.derivedBadge)
        val ouroSandboxed = ouroLive.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, ouroSandboxed.derivedBadge)

        // 3. Live JNI probe WITHOUT installed .gguf/.cact weights marks model-execution axes SKIPPED_NO_WEIGHTS (never 10/10 PASSED!)
        val fgNoWeights = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(liveProbeNoWeights)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, fgNoWeights.derivedBadge)
        assertFalse(fgNoWeights.derivedBadge.isGreenVerified)
        assertEquals(5, fgNoWeights.passedAxisCount)
        assertEquals(5, fgNoWeights.uncheckedAxisCount)
        assertEquals(
            5,
            fgNoWeights.normalizedAxes.count {
                it.status == ModelDoctorAxisStatus.UNCHECKED && it.metricTag == "SKIPPED_NO_WEIGHTS"
            }
        )

        // 4. Quarantined (LFM3-1.7B-Base) CANNOT be un-quarantined by Sandbox, Clamp, or 15s Doctor (even with liveProbeWithWeights)
        val lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Q.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX).derivedBadge)
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Q.applying(ModelHealthAction.CLAMP_LOOPS_L2).derivedBadge)
        val lfm3Doctor = lfm3Q.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR, liveProbeWithWeights)
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Doctor.derivedBadge)
        assertEquals(lfm3Q.doctorRunCount + 1, lfm3Doctor.doctorRunCount)
        assertTrue((lfm3Doctor.lastDoctorDurationSeconds ?: 99.0) <= 15.0)

        // 5. Rule-2 Approved (P1 #3): Quarantined -> Switch to Verified Model stays honest UNVERIFIED until live-probed with verified weights!
        val switchedUnprobed = lfm3Q.applying(ModelHealthAction.SWITCH_TO_VERIFIED_MODEL)
        assertEquals(SovereignModelDoctorReport.functionGemma270mV5_1.profileId, switchedUnprobed.profileId)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, switchedUnprobed.derivedBadge)
        assertFalse(switchedUnprobed.hasLiveProbeReceipt)
        assertFalse(switchedUnprobed.derivedBadge.isGreenVerified)

        val switchedLiveVerified = lfm3Q.applying(ModelHealthAction.SWITCH_TO_VERIFIED_MODEL, liveProbeWithWeights)
        assertEquals(SovereignModelDoctorReport.functionGemma270mV5_1.profileId, switchedLiveVerified.profileId)
        assertEquals(SovereignModelTrustBadge.VERIFIED_FULL_AUTO, switchedLiveVerified.derivedBadge)
        assertTrue(switchedLiveVerified.hasLiveProbeReceipt)
        assertTrue(switchedLiveVerified.derivedBadge.isGreenVerified)

        // 6. Sandboxed draft & Degraded LAN offload NEVER fabricate green after 15s Doctor sweep
        val omniDoctor = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR, liveProbeWithWeights)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, omniDoctor.derivedBadge)
        assertFalse(omniDoctor.derivedBadge.isGreenVerified)

        val qwenDoctor = SovereignModelDoctorReport.qwen4_35bA3bOffloadLan.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR, liveProbeWithWeights)
        assertEquals(SovereignModelTrustBadge.DEGRADED_FALLBACK, qwenDoctor.derivedBadge)
        assertFalse(qwenDoctor.derivedBadge.isGreenVerified)
    }

    @Test
    fun allFiveBadgePalettesClearWcagAaAndAaaContrast() {
        for (badge in SovereignModelTrustBadge.entries) {
            val inkRatio = FreshStylesMaterialKit.wcagContrastRatio(badge.inkHex, badge.surfaceHex)
            assertTrue("Primary ink on '${badge.wireId}' failed WCAG AAA 7:1 (got $inkRatio)", inkRatio >= 7.0)

            val mutedRatio = FreshStylesMaterialKit.wcagContrastRatio(badge.mutedHex, badge.surfaceHex)
            assertTrue("Muted ink on '${badge.wireId}' failed WCAG AA 4.5:1 (got $mutedRatio)", mutedRatio >= 4.5)

            val accentRatio = FreshStylesMaterialKit.wcagContrastRatio(badge.accentHex, badge.surfaceHex)
            assertTrue("Accent ink on '${badge.wireId}' failed WCAG AA 4.5:1 (got $accentRatio)", accentRatio >= 4.5)
        }
    }
}
