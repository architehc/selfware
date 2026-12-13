package design.selfware.substrate

import design.selfware.substrate.ui.AllowedLfm3KvPrecision
import design.selfware.substrate.ui.DeviceHardwareSnapshot
import design.selfware.substrate.ui.DeviceOperatingSystem
import design.selfware.substrate.ui.ExecutionSubstrateKind
import design.selfware.substrate.ui.HardwareCapabilityEvaluator
import design.selfware.substrate.ui.HardwareSetupAndHumanPqState
import design.selfware.substrate.ui.HardwareSetupStudioTab
import design.selfware.substrate.ui.HardwareSiliconTier
import design.selfware.substrate.ui.HighRiskSigningGateOutcome
import design.selfware.substrate.ui.ModelTierRunStatus
import design.selfware.substrate.ui.SetupNextStepAction
import design.selfware.substrate.ui.SetupStepAdvanceOutcome
import design.selfware.substrate.ui.SovereignSetupFsmState
import design.selfware.substrate.ui.SovereignSetupStep
import design.selfware.substrate.ui.SwpohAttackSimulation
import design.selfware.substrate.ui.SwpohAttestationState
import design.selfware.substrate.ui.SwpohEngine
import design.selfware.substrate.ui.SwpohFailureCode
import design.selfware.substrate.ui.SwpohMintOutcome
import design.selfware.substrate.ui.SwpohRebindOutcome
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM unit test suite verifying 1:1 bit-exact cross-platform parity with iOS for:
 * 1. Live Hardware Capability Evaluator ("What My Device Can Run"), thermal/battery downshift,
 *    mandatory 4-bit GSQ / TurboQuant KV lock (never Q8_0/F16), and OS-honest substrates.
 * 2. Deterministic `swpoh1` Proof-of-Human Engine & bit-exact iOS/Android SHA-256 golden vectors.
 * 3. All 5 fail-closed attack modes, 0 B biometric egress guard, redacted `toString()`, and
 *    Lost-Phone revoke + 24-word PQ recovery re-bind preserving exact DID.
 * 4. Monotonic 6-Step Sovereign Setup Loop FSM, high-risk PQ/PoH signing lock until Steps 4 & 5,
 *    and live hardware re-introspection preserving PQ identity.
 */
class HardwareSetupAndHumanPqUnitTest {

    @Test
    fun hardwareCapabilityMatrixThermalBatteryKvLockAndOsHonestyMatchIosParity() {
        // Strict 4-bit GSQ / TurboQuant KV allowlist — NEVER Q8_0, F16, or F32
        assertTrue(AllowedLfm3KvPrecision.isPermittedForLfm3("GsqQ4_0"))
        assertTrue(AllowedLfm3KvPrecision.isPermittedForLfm3("RotatedQ4_0"))
        assertTrue(AllowedLfm3KvPrecision.isPermittedForLfm3("TurboQuantK3V2"))
        assertFalse(AllowedLfm3KvPrecision.isPermittedForLfm3("Q8_0"))
        assertFalse(AllowedLfm3KvPrecision.isPermittedForLfm3("F16"))
        assertFalse(AllowedLfm3KvPrecision.isPermittedForLfm3("F32"))

        // Verify all 6 representative real-silicon tiers
        assertEquals(6, HardwareSiliconTier.entries.size)

        // 1. 2 GB Budget Phone (Android API 33, avail 1150 MB < 1800)
        val r2 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.BUDGET_2GB.defaultSnapshot())
        assertEquals(ModelTierRunStatus.ACTIVE, r2.tier1VoiceRouter.status)
        assertEquals(ModelTierRunStatus.PAUSED, r2.tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.FALLBACK_OCR, r2.tier3VisionSidecar.status)
        assertTrue(r2.tier3VisionSidecar.plainEnglishExplanation.contains("< 50 ms"))
        assertEquals(AllowedLfm3KvPrecision.TURBO_QUANT_K3V2, r2.enforcedLfm3KvPrecision)
        assertEquals(ExecutionSubstrateKind.IN_PROCESS_WASM_WASI, r2.recommendedSubstrate)
        assertFalse(r2.localDockerdSupported)
        assertFalse(r2.substrates.first { it.kind == ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN }.available)

        // 2. 4 GB Compact Phone (iPhone SE, iOS, avail 1650 MB < 1800)
        val r4 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.COMPACT_4GB.defaultSnapshot())
        assertEquals(ModelTierRunStatus.ACTIVE, r4.tier1VoiceRouter.status)
        assertEquals(ModelTierRunStatus.PAUSED, r4.tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.FALLBACK_OCR, r4.tier3VisionSidecar.status)
        assertTrue(r4.tier3VisionSidecar.fallbackEngineLabel?.contains("Apple Vision OCR") == true)
        assertEquals(ExecutionSubstrateKind.IN_PROCESS_WASM_WASI, r4.recommendedSubstrate)
        assertFalse(r4.localDockerdSupported)
        assertFalse(r4.substrates.first { it.kind == ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN }.available)

        // 3. 6 GB Midrange (Android API 34 <= 34, avail 2900 MB >= 1800, < 4200)
        val r6 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.MIDRANGE_6GB.defaultSnapshot())
        assertEquals(ModelTierRunStatus.ACTIVE, r6.tier1VoiceRouter.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r6.tier2LocalCoder.status)
        assertEquals(AllowedLfm3KvPrecision.ROTATED_Q4_0, r6.enforcedLfm3KvPrecision)
        assertEquals(ModelTierRunStatus.FALLBACK_OCR, r6.tier3VisionSidecar.status)
        assertEquals(ExecutionSubstrateKind.IN_PROCESS_WASM_WASI, r6.recommendedSubstrate)
        assertFalse(r6.localDockerdSupported)
        assertFalse(r6.substrates.first { it.kind == ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN }.available)

        // 4. 8 GB Flagship (iPhone 17 Pro, iOS, avail 4400 MB >= 4200)
        val r8 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.FLAGSHIP_8GB.defaultSnapshot())
        assertEquals(ModelTierRunStatus.ACTIVE, r8.tier1VoiceRouter.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r8.tier2LocalCoder.status)
        assertEquals(AllowedLfm3KvPrecision.GSQ_Q4_0, r8.enforcedLfm3KvPrecision)
        assertEquals(ModelTierRunStatus.ACTIVE, r8.tier3VisionSidecar.status)
        assertEquals(ExecutionSubstrateKind.IN_PROCESS_WASM_WASI, r8.recommendedSubstrate)
        assertFalse(r8.localDockerdSupported)
        assertFalse(r8.substrates.first { it.kind == ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN }.available)

        // 5. 12 GB Android 16 AVF Flagship (Android API 36 >= 35 + AVF)
        val r12 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.FLAGSHIP_12GB_AVF.defaultSnapshot())
        assertEquals(ModelTierRunStatus.ACTIVE, r12.tier1VoiceRouter.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r12.tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r12.tier3VisionSidecar.status)
        assertEquals(AllowedLfm3KvPrecision.GSQ_Q4_0, r12.enforcedLfm3KvPrecision)
        assertEquals(ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN, r12.recommendedSubstrate)
        assertTrue(r12.substrates.first { it.kind == ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN }.available)
        assertFalse(r12.localDockerdSupported)

        // 6. 16 GB Tablet / Paired LAN Workstation
        val r16 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.WORKSTATION_16GB.defaultSnapshot())
        assertEquals(ModelTierRunStatus.ACTIVE, r16.tier1VoiceRouter.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r16.tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r16.tier3VisionSidecar.status)
        assertEquals(ExecutionSubstrateKind.PAIRED_LAN_MICRO_VM, r16.recommendedSubstrate)
        assertTrue(r16.substrates.first { it.kind == ExecutionSubstrateKind.PAIRED_LAN_MICRO_VM }.available)
        assertFalse(r16.localDockerdSupported)

        // Thermal downshift boundaries: T1 -> Vision active; T2 -> Vision OCR + LFM3 throttled TurboQuantK3V2; T3 -> LFM3 PAUSED
        val r8T1 = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.FLAGSHIP_8GB.defaultSnapshot().withTelemetry(thermalState = 1)
        )
        assertEquals(ModelTierRunStatus.ACTIVE, r8T1.tier3VisionSidecar.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r8T1.tier2LocalCoder.status)

        val r8T2 = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.FLAGSHIP_8GB.defaultSnapshot().withTelemetry(thermalState = 2)
        )
        assertEquals(ModelTierRunStatus.FALLBACK_OCR, r8T2.tier3VisionSidecar.status)
        assertEquals(ModelTierRunStatus.THROTTLED, r8T2.tier2LocalCoder.status)
        assertEquals(AllowedLfm3KvPrecision.TURBO_QUANT_K3V2, r8T2.enforcedLfm3KvPrecision)

        val r8T3 = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.FLAGSHIP_8GB.defaultSnapshot().withTelemetry(thermalState = 3)
        )
        assertEquals(ModelTierRunStatus.PAUSED, r8T3.tier2LocalCoder.status)
        assertEquals(0, r8T3.tier2LocalCoder.estimatedTokPerSecTenths)
        assertEquals(ModelTierRunStatus.FALLBACK_OCR, r8T3.tier3VisionSidecar.status)
        assertTrue(r8T3.downshiftActive)

        // Battery boundaries: 14% unplugged -> LFM3 AUTO-PAUSED; 14% plugged in -> LFM3 ACTIVE
        val r8BatLow = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.FLAGSHIP_8GB.defaultSnapshot().withTelemetry(thermalState = 0, batteryPct = 14, pluggedIn = false)
        )
        assertEquals(ModelTierRunStatus.PAUSED, r8BatLow.tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.THROTTLED, r8BatLow.tier1VoiceRouter.status)
        assertTrue(r8BatLow.tier2LocalCoder.plainEnglishExplanation.contains("14%"))

        val r8BatPlugged = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.FLAGSHIP_8GB.defaultSnapshot().withTelemetry(thermalState = 0, batteryPct = 14, pluggedIn = true)
        )
        assertEquals(ModelTierRunStatus.ACTIVE, r8BatPlugged.tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.ACTIVE, r8BatPlugged.tier3VisionSidecar.status)

        // Exact RAM boundaries (1799 vs 1800, 4199 vs 4200)
        val snap1799 = DeviceHardwareSnapshot(
            tier = HardwareSiliconTier.COMPACT_4GB, profileLabel = "Boundary 1799",
            platform = DeviceOperatingSystem.ANDROID, osApiLevel = 34, osVersionLabel = "Android 14",
            totalRamMb = 4096, availRamMb = 1799, perfCores = 2, totalCores = 6, gpuLabel = "Vulkan",
            avfHardwareSupported = false, pairedLanAvailable = false, thermalState = 0, batteryPct = 80, pluggedIn = false
        )
        assertEquals(ModelTierRunStatus.PAUSED, HardwareCapabilityEvaluator.evaluate(snap1799).tier2LocalCoder.status)
        assertEquals(ModelTierRunStatus.ACTIVE, HardwareCapabilityEvaluator.evaluate(snap1799.copy(availRamMb = 1800)).tier2LocalCoder.status)

        val snap4199 = snap1799.copy(totalRamMb = 8192, availRamMb = 4199)
        assertEquals(ModelTierRunStatus.FALLBACK_OCR, HardwareCapabilityEvaluator.evaluate(snap4199).tier3VisionSidecar.status)
        assertEquals(ModelTierRunStatus.ACTIVE, HardwareCapabilityEvaluator.evaluate(snap4199.copy(availRamMb = 4200)).tier3VisionSidecar.status)

        // 1-Tap Apply Optimal Hardware Plan
        val studio = HardwareSetupAndHumanPqState.sampleDeterministicState(tier = HardwareSiliconTier.FLAGSHIP_12GB_AVF)
        val (afterApply, plan) = studio.applyOptimalHardwarePlan()
        assertEquals(AllowedLfm3KvPrecision.GSQ_Q4_0, plan.enforcedKvPrecision)
        assertEquals(ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN, plan.selectedSubstrate)
        assertEquals(0, plan.cloudEgressBytes)
        assertEquals(64, plan.planDigestHex.length)
        assertNotNull(afterApply.appliedHardwarePlan)
    }

    @Test
    fun swpoh1DeterministicProofMatchesIosCrossPlatformGoldenVectorAndZeroBiometricLeakToString() {
        val initial = SwpohAttestationState()
        assertEquals(0L, initial.counter)
        assertEquals(0, initial.biometricBytesInPayload)

        val (afterMint, outcome) = SwpohEngine.mintNextProof(initial)
        assertTrue("Expected Minted outcome, got $outcome", outcome is SwpohMintOutcome.Minted)
        val token = (outcome as SwpohMintOutcome.Minted).token

        // Bit-exact match with iOS CryptoKit SHA-256 golden vector!
        assertEquals(SwpohEngine.GOLDEN_PREIMAGE, token.canonicalPreimage)
        assertEquals(SwpohEngine.GOLDEN_SHA256_HEX, token.sha256DigestHex)
        assertEquals(SwpohEngine.GOLDEN_TOKEN_STRING, token.tokenString)
        assertEquals(SwpohEngine.GOLDEN_QR_PAYLOAD, token.qrPayload)
        assertEquals(90, token.qrPayload.toByteArray(Charsets.UTF_8).size)
        assertEquals(1L, token.counter)
        assertEquals(120, token.ttlSec)
        assertEquals(0, token.biometricBytesInPayload)
        assertEquals("UI Deterministic SHA-256 · Rust FIPS 204 Enclave Backing", token.honestBackingLabel)
        assertEquals(1L, afterMint.counter)

        // Zero-biometric-leak toString() & telemetry audit
        val outputs = listOf(afterMint.toString(), token.toString(), afterMint.safeTelemetrySummary())
        for (emitted in outputs) {
            assertTrue("Missing explicit 0 B biometric marker in: $emitted", emitted.contains("biometric_bytes=0 B"))
            assertFalse(emitted.contains("face_embedding"))
            assertFalse(emitted.contains("fingerprint_template"))
            assertFalse(emitted.contains("abandon always make"))
        }
        assertTrue(afterMint.toString().contains("recovery_words=[REDACTED]"))
        assertTrue(token.toString().contains("enclave_secret=[HARDWARE_NON_EXPORTABLE]"))
    }

    @Test
    fun allFiveSwpoh1AttacksFailClosedAndLostPhoneRevokeRebindMatchesGen2GoldenVector() {
        var state = HardwareSetupAndHumanPqState.sampleDeterministicState(
            selectedTab = HardwareSetupStudioTab.HUMAN_BEHIND_KEY,
            mintInitialProof = true
        )
        val originalDid = state.swpoh.pqDid
        val counterBefore = state.swpoh.counter
        assertEquals(1L, counterBefore)

        // All 5 adversarial scenarios MUST fail closed without advancing monotonic counter
        assertEquals(5, SwpohAttackSimulation.entries.size)
        for (attack in SwpohAttackSimulation.entries) {
            val (afterAttack, outcome) = state.runAttackSimulation(attack)
            assertTrue("Attack ${attack.id} MUST return Blocked", outcome is SwpohMintOutcome.Blocked)
            val rejection = (outcome as SwpohMintOutcome.Blocked).rejection
            assertEquals(attack.expectedFailureCode, rejection.code)
            assertEquals("Attack ${attack.id} MUST NOT advance counter", counterBefore, afterAttack.swpoh.counter)
            assertTrue(rejection.plainEnglishReason.isNotBlank())
            state = afterAttack
        }

        // Defense-in-depth: non-zero biometric payload bytes are rejected fail-closed
        val bioLeak = SwpohEngine.evaluateAndMint(
            pqDid = originalDid,
            enclaveDeviceId = state.swpoh.enclaveDeviceId,
            enclaveHardwareBacked = true,
            enclaveBindingActive = true,
            revokedEnclaveIds = emptyList(),
            previousCounter = 1L,
            proposedCounter = 2L,
            challengeNonce = "ch_test",
            issuedAtSec = 1_765_640_030L,
            currentTimeSec = 1_765_640_045L,
            ttlSec = 120,
            localBiometricUnlocked = true,
            livenessGesturePassed = true,
            biometricBytesInPayload = 32
        )
        assertTrue(bioLeak is SwpohMintOutcome.Blocked)
        assertEquals(SwpohFailureCode.BIOMETRIC_EGRESS_VIOLATION, (bioLeak as SwpohMintOutcome.Blocked).rejection.code)

        // Defense-in-depth: TTL > 120s rejected fail-closed
        val badTtl = SwpohEngine.evaluateAndMint(
            pqDid = originalDid,
            enclaveDeviceId = state.swpoh.enclaveDeviceId,
            enclaveHardwareBacked = true,
            enclaveBindingActive = true,
            revokedEnclaveIds = emptyList(),
            previousCounter = 1L,
            proposedCounter = 2L,
            challengeNonce = "ch_test",
            issuedAtSec = 1_765_640_030L,
            currentTimeSec = 1_765_640_035L,
            ttlSec = 121,
            localBiometricUnlocked = true,
            livenessGesturePassed = true,
            biometricBytesInPayload = 0
        )
        assertTrue(badTtl is SwpohMintOutcome.Blocked)
        assertEquals(SwpohFailureCode.EXPIRED_CHALLENGE, (badTtl as SwpohMintOutcome.Blocked).rejection.code)

        // Lost Phone recovery rejects invalid 24-word recovery or missing biometric
        val (_, badWords) = state.executeLostPhoneRevokeAndRebind(
            newEnclaveId = "enclave-silicon-gen2",
            recoveryWordCount = 23,
            recoveryChecksumValid = false
        )
        assertTrue(badWords is SwpohRebindOutcome.Blocked)
        assertEquals(SwpohFailureCode.INVALID_RECOVERY_PHRASE, (badWords as SwpohRebindOutcome.Blocked).rejection.code)

        val (_, noBio) = state.executeLostPhoneRevokeAndRebind(
            newEnclaveId = "enclave-silicon-gen2",
            freshBiometricUnlocked = false
        )
        assertTrue(noBio is SwpohRebindOutcome.Blocked)
        assertEquals(SwpohFailureCode.HEADLESS_BOT_NO_BIOMETRIC, (noBio as SwpohRebindOutcome.Blocked).rejection.code)

        // Valid Lost-Phone revoke + 24-word recovery + fresh biometric re-bind preserves exact DID
        val (afterRebind, rebindOutcome) = state.executeLostPhoneRevokeAndRebind(newEnclaveId = "enclave-silicon-gen2")
        assertTrue(rebindOutcome is SwpohRebindOutcome.Rebound)
        val rebound = rebindOutcome as SwpohRebindOutcome.Rebound
        assertEquals(originalDid, rebound.pqDid)
        assertEquals(originalDid, afterRebind.swpoh.pqDid)
        assertEquals("enclave-silicon-gen1", rebound.revokedEnclaveId)
        assertEquals("enclave-silicon-gen2", rebound.newEnclaveId)
        assertTrue(afterRebind.swpoh.revokedEnclaveIds.contains("enclave-silicon-gen1"))
        assertTrue(afterRebind.swpoh.enclaveBindingActive)

        // Re-binding back to revoked old silicon fails closed
        val (_, reuseRevoked) = afterRebind.executeLostPhoneRevokeAndRebind(newEnclaveId = "enclave-silicon-gen1")
        assertTrue(reuseRevoked is SwpohRebindOutcome.Blocked)
        assertEquals(SwpohFailureCode.REUSED_REVOKED_SILICON, (reuseRevoked as SwpohRebindOutcome.Blocked).rejection.code)

        // Minting on new silicon matches exact iOS Gen-2 golden vector!
        val (_, gen2Outcome) = afterRebind.verifyHumanAndMintProof()
        assertTrue(gen2Outcome is SwpohMintOutcome.Minted)
        val gen2 = (gen2Outcome as SwpohMintOutcome.Minted).token
        assertEquals(originalDid, gen2.pqDid)
        assertEquals("enclave-silicon-gen2", gen2.enclaveDeviceId)
        assertEquals(2L, gen2.counter)
        assertEquals(SwpohEngine.GOLDEN_GEN2_SHA256_HEX, gen2.sha256DigestHex)
        assertEquals(SwpohEngine.GOLDEN_GEN2_TOKEN_STRING, gen2.tokenString)
    }

    @Test
    fun monotonicSixStepSetupFsmGatesHighRiskSigningAndPreservesIdentityOnReintrospect() {
        var state = HardwareSetupAndHumanPqState(
            selectedTab = HardwareSetupStudioTab.SOVEREIGN_SETUP_LOOP,
            detectedTier = HardwareSiliconTier.FLAGSHIP_8GB,
            swpoh = SwpohAttestationState(),
            setupFsm = SovereignSetupFsmState()
        )
        val originalDid = state.swpoh.pqDid

        // Initially 0/6 complete & high-risk signing LOCKED
        assertEquals(0, state.setupFsm.completedCount)
        assertFalse(state.isHighRiskSigningUnlocked)
        assertTrue(state.evaluateHighRiskPqPohSigningGate() is HighRiskSigningGateOutcome.Locked)

        // Out-of-order jump to Step 4 fails closed monotonically
        val (afterSkip, skipOutcome) = state.advanceSetupStep(SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE)
        assertTrue(skipOutcome is SetupStepAdvanceOutcome.Blocked)
        assertEquals(SovereignSetupStep.PROBE_HARDWARE, (skipOutcome as SetupStepAdvanceOutcome.Blocked).missingPrerequisite)
        assertEquals(0, afterSkip.setupFsm.completedCount)

        // Advance Steps 1 -> 4: high-risk signing STILL locked until Step 5!
        state = state.advanceSetupStep(SovereignSetupStep.PROBE_HARDWARE).first
        state = state.advanceSetupStep(SovereignSetupStep.LOCK_MODEL_AND_KV).first
        state = state.advanceSetupStep(SovereignSetupStep.PRIVACY_BUBBLE_AND_PERMISSIONS).first
        state = state.advanceSetupStep(SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE).first
        assertEquals(4, state.setupFsm.completedCount)
        assertFalse("High-risk signing MUST stay locked until Step 5 enclave bind finishes", state.isHighRiskSigningUnlocked)

        // Step 5 unlocks high-risk PQ/PoH signing & mints swpoh1
        state = state.advanceSetupStep(SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND).first
        assertEquals(5, state.setupFsm.completedCount)
        assertTrue(state.isHighRiskSigningUnlocked)
        assertEquals(1L, state.swpoh.counter)
        val gateAfter5 = state.evaluateHighRiskPqPohSigningGate()
        assertTrue(gateAfter5 is HighRiskSigningGateOutcome.Permitted)
        assertEquals(originalDid, (gateAfter5 as HighRiskSigningGateOutcome.Permitted).pqDid)
        assertTrue(gateAfter5.swpohToken.startsWith("swpoh1:"))

        // Live Re-Introspect Hardware mid-setup refreshes plan WITHOUT losing PQ DID, counter, or Steps 4 & 5!
        val switched = state.selectSiliconTier(HardwareSiliconTier.FLAGSHIP_12GB_AVF)
        val (afterReprobe, reprobeReport) = switched.reintrospectHardwarePreservingIdentity()
        assertEquals(ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN, reprobeReport.recommendedSubstrate)
        assertEquals(originalDid, afterReprobe.swpoh.pqDid)
        assertEquals(1L, afterReprobe.swpoh.counter)
        assertTrue(afterReprobe.isHighRiskSigningUnlocked)
        assertTrue(afterReprobe.setupFsm.completedSteps.contains(SovereignSetupStep.PQ_KEY_GENESIS_OR_RESTORE))
        assertTrue(afterReprobe.setupFsm.completedSteps.contains(SovereignSetupStep.HUMAN_BEHIND_KEY_ENCLAVE_BIND))
        assertEquals(ExecutionSubstrateKind.ANDROID_AVF_PKVM_PODMAN, afterReprobe.appliedHardwarePlan?.selectedSubstrate)

        // Complete Step 6 -> 6/6 Ready & trigger all 3 next-step pills
        val finished = afterReprobe.advanceSetupStep(SovereignSetupStep.OFFLINE_VERIFICATION_AND_READY).first
        assertEquals(6, finished.setupFsm.completedCount)
        assertTrue(finished.setupFsm.isAllComplete)

        val s1 = finished.triggerNextStepAction(SetupNextStepAction.BUILD_FIRST_APP_BY_VOICE)
        assertEquals(SetupNextStepAction.BUILD_FIRST_APP_BY_VOICE, s1.setupFsm.lastNextStepAction)
        val s2 = s1.triggerNextStepAction(SetupNextStepAction.OPEN_PQ_WALLET)
        assertEquals(SetupNextStepAction.OPEN_PQ_WALLET, s2.setupFsm.lastNextStepAction)
        val s3 = s2.triggerNextStepAction(SetupNextStepAction.EXPORT_OFFLINE_PROOF_QR)
        assertEquals(HardwareSetupStudioTab.HUMAN_BEHIND_KEY, s3.selectedTab)
        assertNotNull(s3.swpoh.lastProof)
    }
}
