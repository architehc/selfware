package design.selfware.substrate

import design.selfware.substrate.ui.CircuitBreakerCategory
import design.selfware.substrate.ui.CircuitBreakerEvent
import design.selfware.substrate.ui.CircuitBreakerOutcome
import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.LoopedDepthTelemetry
import design.selfware.substrate.ui.ModelDoctorAxis
import design.selfware.substrate.ui.ModelDoctorAxisResult
import design.selfware.substrate.ui.ModelDoctorAxisStatus
import design.selfware.substrate.ui.ModelDoctorProbeRunner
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

    private fun allTenPassedFixtureAxes(): List<ModelDoctorAxisResult> =
        ModelDoctorAxis.entries.map { axis ->
            ModelDoctorAxisResult(
                axis = axis,
                status = ModelDoctorAxisStatus.PASSED,
                metricTag = "MEASURED OK",
                summary = "Measured live pass for ${axis.wireId}"
            )
        }

    @Test
    fun honestBadgeInvariantForbidsGreenVerifiedIfAnySingleAxisFailsOrIsUnchecked() {
        val baseAxes = allTenPassedFixtureAxes()
        val cleanLoop = SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry

        // Mobile P1 #3: Even with 10/10 PASSED axes, missing live probe receipt or doctorRunCount == 0
        // MUST NEVER derive VERIFIED_FULL_AUTO.
        assertEquals(
            SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = false,
                doctorRunCount = 0
            )
        )
        assertEquals(
            SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = true,
                doctorRunCount = 0
            )
        )
        assertEquals(
            SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = false,
                doctorRunCount = 1
            )
        )

        // Positive gate: 10/10 PASSED + valid loop bounds + hasLiveProbeReceipt && doctorRunCount > 0 -> VERIFIED_FULL_AUTO
        assertEquals(
            SovereignModelTrustBadge.VERIFIED_FULL_AUTO,
            SovereignModelTrustBadge.derive(
                axisResults = baseAxes,
                loopTelemetry = cleanLoop,
                hasLiveProbeReceipt = true,
                doctorRunCount = 1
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
                    hasLiveProbeReceipt = true,
                    doctorRunCount = 1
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
                hasLiveProbeReceipt = true,
                doctorRunCount = 1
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
                hasLiveProbeReceipt = true,
                doctorRunCount = 1
            )
        )

        // Any non-zero WAN egress byte leak forces quarantine even if all axes claim PASS with live receipt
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
                hasLiveProbeReceipt = true,
                doctorRunCount = 1
            )
        )
    }

    @Test
    fun builtInFiveGroundedProfilesDeriveExpectedHonestBadgesAndMetrics() {
        assertEquals(5, SovereignModelDoctorReport.builtInProfiles.size)

        // Rule 2 & Rule 3 contract update (Mobile P1 #3): Built-in unprobed catalog profiles start with
        // 0 PASSED axes, hasLiveProbeReceipt = false, and NEVER render VERIFIED_FULL_AUTO or "10/10 Axes PASS".
        val fg = SovereignModelDoctorReport.functionGemma270mV5_1
        assertFalse(fg.hasLiveProbeReceipt)
        assertEquals(0, fg.doctorRunCount)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, fg.derivedBadge)
        assertFalse(fg.derivedBadge.isGreenVerified)
        assertEquals(0, fg.passedAxisCount)
        assertEquals(0, fg.failedAxisCount)
        assertEquals(10, fg.uncheckedAxisCount)
        assertFalse(fg.isZeroEgressVerified)
        assertEquals("0/10 Axes PASS · UNMEASURED · NOT RUN · Egress Unmeasured", fg.honestSummaryLine)
        assertTrue(fg.loopTelemetry.satisfiesLt2MobileBounds)

        val ouro = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq
        assertFalse(ouro.hasLiveProbeReceipt)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, ouro.derivedBadge)
        assertFalse(ouro.derivedBadge.isGreenVerified)
        assertEquals(0, ouro.passedAxisCount)
        assertEquals(9, ouro.uncheckedAxisCount)
        assertTrue(ouro.loopTelemetry.isLoopedArchitecture)
        assertTrue(ouro.loopTelemetry.isClamped)
        assertEquals(2, ouro.loopTelemetry.executedLoops)
        assertEquals(48, ouro.loopTelemetry.effectiveLayers)
        assertTrue(ouro.loopTelemetry.residentMiB <= 760)
        assertTrue(ouro.loopTelemetry.satisfiesLt2MobileBounds)

        // Probed Ouro with 9 passing axes + clamped loop derives LOOP_CLAMPED
        val ouroProbedAxes = allTenPassedFixtureAxes().map { item ->
            if (item.axis == ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP) {
                ModelDoctorAxisResult(item.axis, ModelDoctorAxisStatus.CLAMPED, "L=2/4 · 42°C", "Warm thermal clamp")
            } else {
                item
            }
        }
        val ouroProbed = ouro.running15sModelDoctor(measuredDurationSeconds = 0.21, probedAxes = ouroProbedAxes)
        assertEquals(SovereignModelTrustBadge.LOOP_CLAMPED, ouroProbed.derivedBadge)
        assertFalse(ouroProbed.derivedBadge.isGreenVerified)

        val omni = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, omni.derivedBadge)
        assertFalse(omni.derivedBadge.isGreenVerified)
        assertEquals(0, omni.passedAxisCount)
        assertTrue(omni.uncheckedAxisCount >= 2)
        assertTrue(omni.isWardenSandboxForced)

        val lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Q.derivedBadge)
        assertTrue(lfm3Q.derivedBadge.isExecutionBlocked)
        assertEquals(0, lfm3Q.passedAxisCount)
        assertTrue(lfm3Q.failedAxisCount >= 3)

        val qwen4 = SovereignModelDoctorReport.qwen4_35bA3bOffloadLan
        assertEquals(SovereignModelTrustBadge.DEGRADED_FALLBACK, qwen4.derivedBadge)
        assertFalse(qwen4.derivedBadge.isGreenVerified)
        assertEquals(0, qwen4.passedAxisCount)
        assertTrue(qwen4.isFallbackActive)
        assertTrue(qwen4.uncheckedAxisCount >= 2)

        for (profile in SovereignModelDoctorReport.builtInProfiles) {
            assertEquals(profile, SovereignModelDoctorReport.profileForWireId(profile.profileId))
            assertEquals(10, profile.normalizedAxes.size)
            assertEquals(0, profile.passedAxisCount)
            assertFalse(profile.hasLiveProbeReceipt)
            assertFalse(profile.derivedBadge.isGreenVerified)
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
        val verifiedFg = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(
            measuredDurationSeconds = 0.12,
            probedAxes = allTenPassedFixtureAxes()
        )
        assertEquals(SovereignModelTrustBadge.VERIFIED_FULL_AUTO, verifiedFg.derivedBadge)
        assertTrue(verifiedFg.hasLiveProbeReceipt)

        // 1. Live-Verified -> Keep in Warden Sandbox -> Sandboxed
        val fgSandboxed = verifiedFg.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, fgSandboxed.derivedBadge)
        assertTrue(fgSandboxed.isWardenSandboxForced)
        assertEquals(
            verifiedFg.circuitBreakerLedger.size + 1,
            fgSandboxed.circuitBreakerLedger.size
        )

        val fgSandboxedTwice = fgSandboxed.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX)
        assertEquals(fgSandboxedTwice.circuitBreakerLedger.size, fgSandboxedTwice.circuitBreakerLedger.map { it.id }.toSet().size)

        // 2. Live-Verified -> Clamp Loops (L<=2) -> Loop Clamped
        val fgClamped = verifiedFg.applying(ModelHealthAction.CLAMP_LOOPS_L2)
        assertEquals(SovereignModelTrustBadge.LOOP_CLAMPED, fgClamped.derivedBadge)
        assertTrue(fgClamped.loopTelemetry.isClamped)

        // 3. Loop Clamped (Ouro) -> Keep in Warden Sandbox -> Sandboxed
        val ouroSandboxed = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, ouroSandboxed.derivedBadge)

        // 4. Quarantined (LFM3-1.7B-Base) CANNOT be un-quarantined by Sandbox, Clamp, or 15s Doctor.
        // IO-1 parity: applying(RUN_15S_MODEL_DOCTOR) without bound JNI runtime records unbound diagnostic and MUST NOT fabricate a duration.
        val lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Q.applying(ModelHealthAction.KEEP_IN_WARDEN_SANDBOX).derivedBadge)
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Q.applying(ModelHealthAction.CLAMP_LOOPS_L2).derivedBadge)
        val lfm3Doctor = lfm3Q.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR)
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Doctor.derivedBadge)
        assertFalse(lfm3Doctor.hasLiveProbeReceipt)
        assertEquals("UNMEASURED · NOT RUN", lfm3Doctor.probeStatusBadgeText)
        assertTrue(lfm3Doctor.circuitBreakerLedger.first().title.contains("Model Doctor unverified"))

        val lfm3Measured = lfm3Q.running15sModelDoctor(measuredDurationSeconds = 0.085)
        assertTrue(lfm3Measured.hasLiveProbeReceipt)
        assertEquals(1, lfm3Measured.doctorRunCount)
        assertEquals(SovereignModelTrustBadge.QUARANTINED_BLOCKED, lfm3Measured.derivedBadge)
        assertTrue((lfm3Measured.lastDoctorDurationSeconds ?: 99.0) <= 15.0)

        // 5. Rule 2 contract update (Mobile P1 #3): Quarantined -> Switch to Verified Model selects unprobed catalog target.
        // Without a live probe receipt (hasLiveProbeReceipt == false), derivedBadge MUST remain SANDBOXED_DRAFT_ONLY (NEVER VERIFIED_FULL_AUTO).
        val switched = lfm3Q.applying(ModelHealthAction.SWITCH_TO_VERIFIED_MODEL)
        assertEquals(SovereignModelDoctorReport.functionGemma270mV5_1.profileId, switched.profileId)
        assertFalse(switched.hasLiveProbeReceipt)
        assertEquals(0, switched.doctorRunCount)
        assertEquals(0, switched.passedAxisCount)
        assertEquals(10, switched.uncheckedAxisCount)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, switched.derivedBadge)
        assertFalse(switched.derivedBadge.isGreenVerified)
        assertEquals("UNMEASURED · NOT RUN", switched.probeStatusBadgeText)

        // Running RUN_15S_MODEL_DOCTOR with an injected live probe runner invokes the callback and upgrades to VERIFIED_FULL_AUTO
        // ONLY after a real measured 10/10 pass receipt is recorded.
        var runnerInvocations = 0
        val liveRunner = ModelDoctorProbeRunner { current ->
            runnerInvocations++
            current.running15sModelDoctor(
                measuredDurationSeconds = 0.145,
                probedAxes = allTenPassedFixtureAxes()
            )
        }
        val switchedAfterLiveProbe = switched.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR, probeRunner = liveRunner)
        assertEquals(1, runnerInvocations)
        assertTrue(switchedAfterLiveProbe.hasLiveProbeReceipt)
        assertEquals(1, switchedAfterLiveProbe.doctorRunCount)
        assertEquals(10, switchedAfterLiveProbe.passedAxisCount)
        assertEquals(SovereignModelTrustBadge.VERIFIED_FULL_AUTO, switchedAfterLiveProbe.derivedBadge)
        assertTrue(switchedAfterLiveProbe.derivedBadge.isGreenVerified)
        assertTrue(switchedAfterLiveProbe.isZeroEgressVerified)
        assertTrue(switchedAfterLiveProbe.probeStatusBadgeText.contains("MEASURED 0.15s · RUN #1"))

        // 6. Sandboxed draft & Degraded LAN offload NEVER fabricate green after 15s Doctor sweep
        val omniDoctor = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR)
        assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, omniDoctor.derivedBadge)
        assertFalse(omniDoctor.derivedBadge.isGreenVerified)

        val qwenDoctor = SovereignModelDoctorReport.qwen4_35bA3bOffloadLan.applying(ModelHealthAction.RUN_15S_MODEL_DOCTOR)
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
