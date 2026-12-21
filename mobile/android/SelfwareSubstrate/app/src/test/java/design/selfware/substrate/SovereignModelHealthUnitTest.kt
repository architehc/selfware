package design.selfware.substrate

import design.selfware.substrate.bridge.DeviceCompatibilityMetrics
import design.selfware.substrate.bridge.DeviceProbeReport
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.ModelCompatibilityEntry
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.ModelCompatibilityStatus
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.VerifiedModelEntry
import design.selfware.substrate.ui.AllPinnedModelCatalog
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
import design.selfware.substrate.ui.OnDiskGgufInspection
import design.selfware.substrate.ui.SovereignModelDoctorReport
import design.selfware.substrate.ui.SovereignModelTrustBadge
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.file.Files
import java.security.MessageDigest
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

    private fun buildMinimalGgufV3Bytes(license: String? = null): ByteArray {
        val out = ByteArrayOutputStream()
        fun writeLeInt(v: Int) {
            out.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(v).array())
        }
        fun writeLeLong(v: Long) {
            out.write(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(v).array())
        }
        fun writeGgufString(s: String) {
            val utf8 = s.toByteArray(Charsets.UTF_8)
            writeLeLong(utf8.size.toLong())
            out.write(utf8)
        }
        writeLeInt(OnDiskGgufInspection.GGUF_MAGIC_LE_U32)
        writeLeInt(3) // GGUF v3
        writeLeLong(0L) // tensor_count
        if (license != null) {
            writeLeLong(1L) // kv_count
            writeGgufString("general.license")
            writeLeInt(8) // GGUF_METADATA_VALUE_TYPE_STRING
            writeGgufString(license)
        } else {
            writeLeLong(0L)
        }
        writeLeLong(0x0102030405060708L)
        return out.toByteArray()
    }

    @Test
    fun probedEvaluatorNeverMarksSha256LicenseLoopThermalOrWardenPassWithoutRealMeasurements() {
        val catalogEntry = AllPinnedModelCatalog.first()
        val fakeProbe = DeviceProbeReport(
            totalRamBytes = 8L * 1024L * 1024L * 1024L,
            availableRamBytes = 3_200L * 1024L * 1024L,
            deviceTier = "tier_1_flagship",
            recommendedKvPrecision = KvPrecision.ROTATED_Q4_0,
            recommendedMaxContext = 8192,
            gpuBackend = "vulkan",
            perfCpuCores = 8,
            ok = true
        )
        val fakeCompat = ModelCompatibilityReport(
            ok = true,
            deviceMetrics = DeviceCompatibilityMetrics(
                platform = "android",
                totalRamMb = 8192L,
                availableRamMb = 3200L
            ),
            models = listOf(
                ModelCompatibilityEntry(
                    modelId = catalogEntry.id,
                    filename = catalogEntry.filename,
                    tier = "tier_0",
                    sizeBytes = 290L * 1024L * 1024L,
                    estimatedRamMb = 290L,
                    storageRequiredMb = 300L,
                    status = ModelCompatibilityStatus.COMPATIBLE,
                    cachedOnDisk = true,
                    sha256Verified = true
                )
            )
        )
        val fakeMeasuredLedger = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            airGapLocked = true,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            activeModels = listOf(
                VerifiedModelEntry(
                    id = catalogEntry.id,
                    name = catalogEntry.displayName,
                    filename = catalogEntry.filename,
                    role = "router",
                    quantization = "Q4_K_M",
                    sizeBytes = 290L * 1024L * 1024L,
                    sha256 = catalogEntry.expectedSha256,
                    sha256Verified = true,
                    loaded = true
                )
            ),
            cloudBytesMeasured = true,
            lanBytesMeasured = true,
            osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO,
            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
            ledgerDegraded = false,
            securityStatus = LedgerSecurityStatus.MEASURED
        )

        // 1. No on-disk GGUF file inspected (modelsDir = null), thermal UNMEASURED, loop halting null, warden null:
        //    Even though compat + ledger claim sha256Verified=true & deviceProbe.ok=true,
        //    A1 (SHA-256), A3 (License), A9 (Loop/Thermal), and A10 (Warden) MUST all stay UNCHECKED ("UNMEASURED")!
        val basePrior = SovereignModelDoctorReport.functionGemma270mV5_1
        assertFalse(basePrior.loopTelemetry.thermalCelsiusMeasured)
        assertEquals("UNMEASURED", basePrior.loopTelemetry.thermalDisplayText)

        val (unmeasuredAxes, unmeasuredLoop) = SovereignModelDoctorReport.evaluateProbedAxesFromMeasurements(
            priorReport = basePrior,
            deviceProbe = fakeProbe,
            ledger = fakeMeasuredLedger,
            compat = fakeCompat,
            modelsDir = null,
            airGapHardLock = true,
            measuredUidTxBytes = 1024L,
            postLockUidTxDelta = 0L,
            measuredThermalLevel = MobileThermalLevel.UNMEASURED,
            measuredLoopHaltingPassed = null,
            measuredWardenContainmentPassed = null
        )
        fun axisOf(list: List<ModelDoctorAxisResult>, target: ModelDoctorAxis): ModelDoctorAxisResult =
            list.first { it.axis == target }

        for (mustNotPass in listOf(
            ModelDoctorAxis.SUPPLY_CHAIN_HASH,
            ModelDoctorAxis.STATIC_AST_AND_CUSTOM_CODE,
            ModelDoctorAxis.OSI_LICENSE_COMPLIANCE,
            ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP,
            ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT
        )) {
            val res = axisOf(unmeasuredAxes, mustNotPass)
            assertEquals(
                "Axis ${mustNotPass.wireId} must NEVER pass when unmeasured (got ${res.status}: ${res.summary})",
                ModelDoctorAxisStatus.UNCHECKED,
                res.status
            )
            assertEquals("UNMEASURED", res.metricTag)
        }
        assertFalse(unmeasuredLoop.thermalCelsiusMeasured)
        assertEquals("UNMEASURED", unmeasuredLoop.thermalDisplayText)

        // 2. Stage a real GGUF v3 file on disk WITH an OSI license ("apache-2.0") and matching 64-hex SHA-256:
        //    - Missing general.license -> A3 stays UNCHECKED ("UNMEASURED")
        //    - Non-OSI general.license ("gemma-terms-custom") -> A3 FAILS ("NON-OSI LICENSE")
        //    - OSI general.license ("apache-2.0") -> A1, A2, A3 PASS;
        //      A9 still stays UNCHECKED if thermal is NOMINAL but measuredLoopHaltingPassed == null (or vice versa);
        //      A10 still stays UNCHECKED until measuredWardenContainmentPassed == true!
        val tempDir = Files.createTempDirectory("sw_doctor_honesty_test").toFile()
        try {
            val noLicenseBytes = buildMinimalGgufV3Bytes(license = null)
            val noLicenseSha = MessageDigest.getInstance("SHA-256")
                .digest(noLicenseBytes)
                .joinToString("") { "%02x".format(it) }
            val modelFile = File(tempDir, "test_router.gguf").apply { writeBytes(noLicenseBytes) }
            val ledgerNoLicense = fakeMeasuredLedger.copy(
                activeModels = listOf(
                    VerifiedModelEntry(
                        id = "custom_router",
                        name = "Custom Router",
                        filename = modelFile.name,
                        role = "router",
                        quantization = "Q4_K_M",
                        sizeBytes = noLicenseBytes.size.toLong(),
                        sha256 = noLicenseSha,
                        sha256Verified = true,
                        loaded = true
                    )
                )
            )
            val (noLicAxes, _) = SovereignModelDoctorReport.evaluateProbedAxesFromMeasurements(
                priorReport = basePrior,
                deviceProbe = fakeProbe,
                ledger = ledgerNoLicense,
                compat = null,
                modelsDir = tempDir,
                airGapHardLock = true,
                measuredUidTxBytes = 1024L,
                postLockUidTxDelta = 0L,
                measuredThermalLevel = MobileThermalLevel.NOMINAL,
                measuredLoopHaltingPassed = null,
                measuredWardenContainmentPassed = null
            )
            assertEquals(ModelDoctorAxisStatus.PASSED, axisOf(noLicAxes, ModelDoctorAxis.SUPPLY_CHAIN_HASH).status)
            assertEquals(ModelDoctorAxisStatus.PASSED, axisOf(noLicAxes, ModelDoctorAxis.STATIC_AST_AND_CUSTOM_CODE).status)
            assertEquals(ModelDoctorAxisStatus.UNCHECKED, axisOf(noLicAxes, ModelDoctorAxis.OSI_LICENSE_COMPLIANCE).status)
            assertEquals(ModelDoctorAxisStatus.UNCHECKED, axisOf(noLicAxes, ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP).status)
            assertEquals(ModelDoctorAxisStatus.UNCHECKED, axisOf(noLicAxes, ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT).status)

            // Non-OSI license in GGUF header -> FAILED
            val nonOsiBytes = buildMinimalGgufV3Bytes(license = "gemma-terms-proprietary")
            val nonOsiSha = MessageDigest.getInstance("SHA-256")
                .digest(nonOsiBytes)
                .joinToString("") { "%02x".format(it) }
            modelFile.writeBytes(nonOsiBytes)
            val ledgerNonOsi = ledgerNoLicense.copy(
                activeModels = listOf(ledgerNoLicense.activeModels.first().copy(sha256 = nonOsiSha))
            )
            val (nonOsiAxes, _) = SovereignModelDoctorReport.evaluateProbedAxesFromMeasurements(
                priorReport = basePrior,
                deviceProbe = fakeProbe,
                ledger = ledgerNonOsi,
                compat = null,
                modelsDir = tempDir,
                airGapHardLock = true,
                measuredUidTxBytes = 1024L,
                postLockUidTxDelta = 0L
            )
            assertEquals(ModelDoctorAxisStatus.FAILED, axisOf(nonOsiAxes, ModelDoctorAxis.OSI_LICENSE_COMPLIANCE).status)

            // OSI Apache-2.0 license + measured thermal NOMINAL + measured loop halting + measured warden containment -> PASS
            val osiBytes = buildMinimalGgufV3Bytes(license = "apache-2.0")
            val osiSha = MessageDigest.getInstance("SHA-256")
                .digest(osiBytes)
                .joinToString("") { "%02x".format(it) }
            modelFile.writeBytes(osiBytes)
            val ledgerOsi = ledgerNoLicense.copy(
                activeModels = listOf(ledgerNoLicense.activeModels.first().copy(sha256 = osiSha))
            )
            val (measuredAxes, measuredLoop) = SovereignModelDoctorReport.evaluateProbedAxesFromMeasurements(
                priorReport = basePrior,
                deviceProbe = fakeProbe,
                ledger = ledgerOsi,
                compat = null,
                modelsDir = tempDir,
                airGapHardLock = true,
                measuredUidTxBytes = 1024L,
                postLockUidTxDelta = 0L,
                measuredThermalLevel = MobileThermalLevel.NOMINAL,
                measuredLoopHaltingPassed = true,
                measuredWardenContainmentPassed = true
            )
            assertEquals(ModelDoctorAxisStatus.PASSED, axisOf(measuredAxes, ModelDoctorAxis.SUPPLY_CHAIN_HASH).status)
            assertEquals(ModelDoctorAxisStatus.PASSED, axisOf(measuredAxes, ModelDoctorAxis.OSI_LICENSE_COMPLIANCE).status)
            assertEquals("APACHE-2.0", axisOf(measuredAxes, ModelDoctorAxis.OSI_LICENSE_COMPLIANCE).metricTag)
            assertEquals(ModelDoctorAxisStatus.PASSED, axisOf(measuredAxes, ModelDoctorAxis.LOOPED_HALTING_AND_THERMAL_CAP).status)
            assertEquals(ModelDoctorAxisStatus.PASSED, axisOf(measuredAxes, ModelDoctorAxis.WARDEN_SANDBOX_CONTAINMENT).status)
            assertEquals("NOMINAL", measuredLoop.thermalDisplayText)
        } finally {
            tempDir.deleteRecursively()
        }
    }
}
