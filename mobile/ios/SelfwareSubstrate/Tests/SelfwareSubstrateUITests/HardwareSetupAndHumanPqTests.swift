import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Sovereign Hardware Setup, Introspection & Human-Behind-Key (swpoh1) iOS Test Suite

final class HardwareSetupAndHumanPqTests: XCTestCase {

    // MARK: - 1. Hardware Introspection Matrix, Thermal/Battery Downshift, 4-Bit GSQ KV Lock & OS Substrate Honesty

    func testHardwareIntrospectionMatrixThermalBatteryDownshiftKvLockAndOsHonesty() {
        // Strict 4-bit GSQ / TurboQuant KV precision allowlist — NEVER Q8_0, F16, or F32
        XCTAssertTrue(AllowedLfm3KvPrecision.isPermittedForLfm3("GsqQ4_0"))
        XCTAssertTrue(AllowedLfm3KvPrecision.isPermittedForLfm3("RotatedQ4_0"))
        XCTAssertTrue(AllowedLfm3KvPrecision.isPermittedForLfm3("TurboQuantK3V2"))
        XCTAssertFalse(AllowedLfm3KvPrecision.isPermittedForLfm3("Q8_0"))
        XCTAssertFalse(AllowedLfm3KvPrecision.isPermittedForLfm3("F16"))
        XCTAssertFalse(AllowedLfm3KvPrecision.isPermittedForLfm3("F32"))

        // Verify all 6 representative real-silicon tiers
        XCTAssertEqual(HardwareSiliconTier.allCases.count, 6)

        // 1. 2 GB Budget Phone (Android API 33, avail 1150 MB < 1800)
        let r2 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.budget2Gb.defaultSnapshot)
        XCTAssertEqual(r2.tier1VoiceRouter.status, .active)
        XCTAssertEqual(r2.tier2LocalCoder.status, .paused)
        XCTAssertEqual(r2.tier3VisionSidecar.status, .fallbackOcr)
        XCTAssertTrue(r2.tier3VisionSidecar.plainEnglishExplanation.contains("< 50 ms"))
        XCTAssertEqual(r2.enforcedLfm3KvPrecision, .turboQuantK3V2)
        XCTAssertEqual(r2.recommendedSubstrate, .inProcessWasmWasi)
        XCTAssertFalse(r2.localDockerdSupported)
        XCTAssertFalse(r2.substrates.first(where: { $0.kind == .androidAvfPkvmPodman })!.available)

        // 2. 4 GB Compact Phone (iPhone SE, iOS, avail 1650 MB < 1800)
        let r4 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.compact4Gb.defaultSnapshot)
        XCTAssertEqual(r4.tier1VoiceRouter.status, .active)
        XCTAssertEqual(r4.tier2LocalCoder.status, .paused)
        XCTAssertEqual(r4.tier3VisionSidecar.status, .fallbackOcr)
        XCTAssertTrue(r4.tier3VisionSidecar.fallbackEngineLabel?.contains("Apple Vision OCR") == true)
        XCTAssertEqual(r4.recommendedSubstrate, .inProcessWasmWasi)
        XCTAssertFalse(r4.localDockerdSupported)
        XCTAssertFalse(r4.substrates.first(where: { $0.kind == .androidAvfPkvmPodman })!.available)

        // 3. 6 GB Midrange (Android API 34 <= 34, avail 2900 MB >= 1800, < 4200)
        let r6 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.midrange6Gb.defaultSnapshot)
        XCTAssertEqual(r6.tier1VoiceRouter.status, .active)
        XCTAssertEqual(r6.tier2LocalCoder.status, .active)
        XCTAssertEqual(r6.enforcedLfm3KvPrecision, .rotatedQ4_0)
        XCTAssertEqual(r6.tier3VisionSidecar.status, .fallbackOcr)
        XCTAssertEqual(r6.recommendedSubstrate, .inProcessWasmWasi)
        XCTAssertFalse(r6.localDockerdSupported)
        XCTAssertFalse(r6.substrates.first(where: { $0.kind == .androidAvfPkvmPodman })!.available)

        // 4. 8 GB Flagship (iPhone 17 Pro, iOS, avail 4400 MB >= 4200, thermal 0 <= 1)
        let r8 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.flagship8Gb.defaultSnapshot)
        XCTAssertEqual(r8.tier1VoiceRouter.status, .active)
        XCTAssertEqual(r8.tier2LocalCoder.status, .active)
        XCTAssertEqual(r8.enforcedLfm3KvPrecision, .gsqQ4_0)
        XCTAssertEqual(r8.tier3VisionSidecar.status, .active)
        XCTAssertEqual(r8.recommendedSubstrate, .inProcessWasmWasi)
        XCTAssertFalse(r8.localDockerdSupported)
        XCTAssertFalse(r8.substrates.first(where: { $0.kind == .androidAvfPkvmPodman })!.available)

        // 5. 12 GB Android 16 AVF Flagship (Android API 36 >= 35 + AVF)
        let r12 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.flagship12GbAvf.defaultSnapshot)
        XCTAssertEqual(r12.tier1VoiceRouter.status, .active)
        XCTAssertEqual(r12.tier2LocalCoder.status, .active)
        XCTAssertEqual(r12.tier3VisionSidecar.status, .active)
        XCTAssertEqual(r12.enforcedLfm3KvPrecision, .gsqQ4_0)
        XCTAssertEqual(r12.recommendedSubstrate, .androidAvfPkvmPodman)
        XCTAssertTrue(r12.substrates.first(where: { $0.kind == .androidAvfPkvmPodman })!.available)
        XCTAssertFalse(r12.localDockerdSupported)

        // 6. 16 GB Tablet / Paired LAN Workstation
        let r16 = HardwareCapabilityEvaluator.evaluate(HardwareSiliconTier.workstation16Gb.defaultSnapshot)
        XCTAssertEqual(r16.tier1VoiceRouter.status, .active)
        XCTAssertEqual(r16.tier2LocalCoder.status, .active)
        XCTAssertEqual(r16.tier3VisionSidecar.status, .active)
        XCTAssertEqual(r16.recommendedSubstrate, .pairedLanMicroVm)
        XCTAssertTrue(r16.substrates.first(where: { $0.kind == .pairedLanMicroVm })!.available)
        XCTAssertFalse(r16.localDockerdSupported)

        // Boundary thermal downshift on 8 GB flagship:
        // thermal 1 -> Vision active; thermal 2 -> Vision OCR fallback + LFM3 throttled to TurboQuantK3V2;
        // thermal 3 -> LFM3 AUTO-PAUSED!
        let r8Thermal1 = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.flagship8Gb.defaultSnapshot.withTelemetry(thermalState: 1)
        )
        XCTAssertEqual(r8Thermal1.tier3VisionSidecar.status, .active)
        XCTAssertEqual(r8Thermal1.tier2LocalCoder.status, .active)

        let r8Thermal2 = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.flagship8Gb.defaultSnapshot.withTelemetry(thermalState: 2)
        )
        XCTAssertEqual(r8Thermal2.tier3VisionSidecar.status, .fallbackOcr)
        XCTAssertEqual(r8Thermal2.tier2LocalCoder.status, .throttled)
        XCTAssertEqual(r8Thermal2.enforcedLfm3KvPrecision, .turboQuantK3V2)

        let r8Thermal3 = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.flagship8Gb.defaultSnapshot.withTelemetry(thermalState: 3)
        )
        XCTAssertEqual(r8Thermal3.tier2LocalCoder.status, .paused)
        XCTAssertEqual(r8Thermal3.tier2LocalCoder.estimatedTokPerSecTenths, 0)
        XCTAssertEqual(r8Thermal3.tier3VisionSidecar.status, .fallbackOcr)
        XCTAssertTrue(r8Thermal3.downshiftActive)

        // Boundary battery downshift: 14% unplugged -> LFM3 AUTO-PAUSED; 14% plugged in -> LFM3 ACTIVE!
        let r8LowBatUnplugged = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.flagship8Gb.defaultSnapshot.withTelemetry(thermalState: 0, batteryPct: 14, pluggedIn: false)
        )
        XCTAssertEqual(r8LowBatUnplugged.tier2LocalCoder.status, .paused)
        XCTAssertEqual(r8LowBatUnplugged.tier1VoiceRouter.status, .throttled)
        XCTAssertTrue(r8LowBatUnplugged.tier2LocalCoder.plainEnglishExplanation.contains("14%"))

        let r8LowBatPlugged = HardwareCapabilityEvaluator.evaluate(
            HardwareSiliconTier.flagship8Gb.defaultSnapshot.withTelemetry(thermalState: 0, batteryPct: 14, pluggedIn: true)
        )
        XCTAssertEqual(r8LowBatPlugged.tier2LocalCoder.status, .active)
        XCTAssertEqual(r8LowBatPlugged.tier3VisionSidecar.status, .active)

        // Exact RAM boundaries (1799 vs 1800, 4199 vs 4200)
        let boundary1799 = DeviceHardwareSnapshot(
            tier: .compact4Gb, profileLabel: "Boundary 1799", platform: .ios, osApiLevel: 18, osVersionLabel: "iOS 18",
            totalRamMb: 4096, availRamMb: 1799, perfCores: 2, totalCores: 6, gpuLabel: "Metal",
            avfHardwareSupported: false, pairedLanAvailable: false, thermalState: 0, batteryPct: 80, pluggedIn: false
        )
        XCTAssertEqual(HardwareCapabilityEvaluator.evaluate(boundary1799).tier2LocalCoder.status, .paused)

        let boundary1800 = DeviceHardwareSnapshot(
            tier: .compact4Gb, profileLabel: "Boundary 1800", platform: .ios, osApiLevel: 18, osVersionLabel: "iOS 18",
            totalRamMb: 4096, availRamMb: 1800, perfCores: 2, totalCores: 6, gpuLabel: "Metal",
            avfHardwareSupported: false, pairedLanAvailable: false, thermalState: 0, batteryPct: 80, pluggedIn: false
        )
        XCTAssertEqual(HardwareCapabilityEvaluator.evaluate(boundary1800).tier2LocalCoder.status, .active)

        let boundary4199 = DeviceHardwareSnapshot(
            tier: .flagship8Gb, profileLabel: "Boundary 4199", platform: .ios, osApiLevel: 26, osVersionLabel: "iOS 26",
            totalRamMb: 8192, availRamMb: 4199, perfCores: 4, totalCores: 6, gpuLabel: "Metal",
            avfHardwareSupported: false, pairedLanAvailable: false, thermalState: 0, batteryPct: 80, pluggedIn: false
        )
        XCTAssertEqual(HardwareCapabilityEvaluator.evaluate(boundary4199).tier3VisionSidecar.status, .fallbackOcr)

        let boundary4200 = DeviceHardwareSnapshot(
            tier: .flagship8Gb, profileLabel: "Boundary 4200", platform: .ios, osApiLevel: 26, osVersionLabel: "iOS 26",
            totalRamMb: 8192, availRamMb: 4200, perfCores: 4, totalCores: 6, gpuLabel: "Metal",
            avfHardwareSupported: false, pairedLanAvailable: false, thermalState: 0, batteryPct: 80, pluggedIn: false
        )
        XCTAssertEqual(HardwareCapabilityEvaluator.evaluate(boundary4200).tier3VisionSidecar.status, .active)

        // 1-Tap Apply Optimal Hardware Plan
        var studio = HardwareSetupAndHumanPqState.sampleDeterministicState(tier: .flagship12GbAvf)
        let plan = studio.applyOptimalHardwarePlan()
        XCTAssertEqual(plan.enforcedKvPrecision, .gsqQ4_0)
        XCTAssertEqual(plan.selectedSubstrate, .androidAvfPkvmPodman)
        XCTAssertEqual(plan.cloudEgressBytes, 0)
        XCTAssertEqual(plan.planDigestHex.count, 64)
        XCTAssertNotNil(studio.appliedHardwarePlan)
    }

    // MARK: - 2. Deterministic swpoh1 Proof & Cross-Platform SHA-256 Golden Vector

    func testSwpoh1DeterministicProofMatchesCrossPlatformGoldenVector() {
        var swpoh = SwpohAttestationState()
        XCTAssertEqual(swpoh.counter, 0)
        XCTAssertEqual(swpoh.biometricBytesInPayload, 0)

        let outcome = SwpohEngine.mintNextProof(state: &swpoh)
        guard case .minted(let token) = outcome else {
            return XCTFail("Expected .minted for canonical golden vector, got \(outcome)")
        }

        XCTAssertEqual(token.canonicalPreimage, SwpohEngine.goldenPreimage)
        XCTAssertEqual(token.sha256DigestHex, SwpohEngine.goldenSha256Hex)
        XCTAssertEqual(token.tokenString, SwpohEngine.goldenTokenString)
        XCTAssertEqual(token.qrPayload, SwpohEngine.goldenQrPayload)
        XCTAssertEqual(token.qrPayload.utf8.count, 90)
        XCTAssertEqual(token.counter, 1)
        XCTAssertEqual(token.ttlSec, 120)
        XCTAssertEqual(token.biometricBytesInPayload, 0)
        XCTAssertEqual(token.honestBackingLabel, "UI Deterministic SHA-256 · Rust FIPS 204 Enclave Backing")
        XCTAssertEqual(swpoh.counter, 1)

        // Strict redacted descriptions confirm 0 biometric & 0 seed leak
        for emitted in [String(describing: swpoh), String(reflecting: swpoh), String(describing: token), swpoh.safeTelemetrySummary()] {
            XCTAssertTrue(emitted.contains("biometric_bytes=0 B"), "Missing explicit 0 B biometric marker in: \(emitted)")
            XCTAssertFalse(emitted.contains("face_embedding"))
            XCTAssertFalse(emitted.contains("fingerprint_template"))
            XCTAssertFalse(emitted.contains("abandon always make"))
        }
        XCTAssertTrue(String(describing: swpoh).contains("recovery_words=[REDACTED]"))
        XCTAssertTrue(String(describing: token).contains("enclave_secret=[HARDWARE_NON_EXPORTABLE]"))
    }

    // MARK: - 3. All 5 Fail-Closed Attack Modes, 0 B Biometric Guard & Lost-Phone Revoke/Re-Bind

    func testAllFiveSwpoh1AttackModesFailClosedAndLostPhoneRevokeRebindPreservesDid() {
        var state = HardwareSetupAndHumanPqState.sampleDeterministicState(
            selectedTab: .humanBehindKey,
            mintInitialProof: true
        )
        let originalDid = state.swpoh.pqDid
        let counterBeforeAttacks = state.swpoh.counter
        XCTAssertEqual(counterBeforeAttacks, 1)

        // All 5 interactive adversarial scenarios MUST fail closed without advancing counter
        XCTAssertEqual(SwpohAttackSimulation.allCases.count, 5)
        for attack in SwpohAttackSimulation.allCases {
            let outcome = state.runAttackSimulation(attack)
            guard case .blocked(let rejection) = outcome else {
                return XCTFail("Attack '\(attack.rawValue)' MUST fail closed, got \(outcome)")
            }
            XCTAssertEqual(rejection.code, attack.expectedFailureCode)
            XCTAssertEqual(state.swpoh.counter, counterBeforeAttacks, "Attack '\(attack.rawValue)' must NEVER advance monotonic counter")
            XCTAssertFalse(rejection.plainEnglishReason.isEmpty)
        }

        // Defense-in-depth: non-zero biometric payload bytes are strictly rejected fail-closed
        let bioLeakOutcome = SwpohEngine.evaluateAndMint(
            pqDid: originalDid,
            enclaveDeviceId: state.swpoh.enclaveDeviceId,
            enclaveHardwareBacked: true,
            enclaveBindingActive: true,
            revokedEnclaveIds: [],
            previousCounter: 1,
            proposedCounter: 2,
            challengeNonce: "ch_test",
            issuedAtSec: 1_765_640_030,
            currentTimeSec: 1_765_640_045,
            ttlSec: 120,
            localBiometricUnlocked: true,
            livenessGesturePassed: true,
            biometricBytesInPayload: 32
        )
        guard case .blocked(let bioRejection) = bioLeakOutcome else {
            return XCTFail("Non-zero biometric bytes MUST be blocked fail-closed")
        }
        XCTAssertEqual(bioRejection.code, .biometricEgressViolation)

        // Defense-in-depth: TTL > 120s is rejected even if currentTime == issuedAt
        let badTtlOutcome = SwpohEngine.evaluateAndMint(
            pqDid: originalDid,
            enclaveDeviceId: state.swpoh.enclaveDeviceId,
            enclaveHardwareBacked: true,
            enclaveBindingActive: true,
            revokedEnclaveIds: [],
            previousCounter: 1,
            proposedCounter: 2,
            challengeNonce: "ch_test",
            issuedAtSec: 1_765_640_030,
            currentTimeSec: 1_765_640_035,
            ttlSec: 121,
            localBiometricUnlocked: true,
            livenessGesturePassed: true,
            biometricBytesInPayload: 0
        )
        guard case .blocked(let ttlRejection) = badTtlOutcome else {
            return XCTFail("TTL > 120s MUST be rejected fail-closed")
        }
        XCTAssertEqual(ttlRejection.code, .expiredChallenge)

        // Lost Phone flow: re-bind without biometric or with wrong word count fails closed
        let badRecovery = state.executeLostPhoneRevokeAndRebind(
            newEnclaveId: "enclave-silicon-gen2",
            recoveryWordCount: 23,
            recoveryChecksumValid: false,
            freshBiometricUnlocked: true,
            freshLivenessPassed: true
        )
        guard case .blocked(let recErr) = badRecovery else {
            return XCTFail("Re-bind with 23 words MUST fail closed")
        }
        XCTAssertEqual(recErr.code, .invalidRecoveryPhrase)

        let noBioRebind = state.executeLostPhoneRevokeAndRebind(
            newEnclaveId: "enclave-silicon-gen2",
            recoveryWordCount: 24,
            recoveryChecksumValid: true,
            freshBiometricUnlocked: false,
            freshLivenessPassed: true
        )
        guard case .blocked(let bioRebindErr) = noBioRebind else {
            return XCTFail("Re-bind without fresh human biometric MUST fail closed")
        }
        XCTAssertEqual(bioRebindErr.code, .headlessBotNoBiometric)

        // Valid Lost-Phone Revoke Old Device & Re-Bind on New Silicon (24-Word PQ Recovery)
        let rebindOutcome = state.executeLostPhoneRevokeAndRebind(newEnclaveId: "enclave-silicon-gen2")
        guard case .rebound(let preservedDid, let revokedOld, let newSilicon, let ctr) = rebindOutcome else {
            return XCTFail("Expected .rebound on valid 24-word + fresh biometric recovery, got \(rebindOutcome)")
        }
        XCTAssertEqual(preservedDid, originalDid)
        XCTAssertEqual(state.swpoh.pqDid, originalDid)
        XCTAssertEqual(revokedOld, "enclave-silicon-gen1")
        XCTAssertEqual(newSilicon, "enclave-silicon-gen2")
        XCTAssertTrue(state.swpoh.revokedEnclaveIds.contains("enclave-silicon-gen1"))
        XCTAssertTrue(state.swpoh.enclaveBindingActive)
        XCTAssertEqual(ctr, 1)

        // Attempting to re-bind back onto the revoked old silicon fails closed
        let reuseRevoked = state.executeLostPhoneRevokeAndRebind(newEnclaveId: "enclave-silicon-gen1")
        guard case .blocked(let reuseErr) = reuseRevoked else {
            return XCTFail("Reusing revoked enclave ID MUST fail closed")
        }
        XCTAssertEqual(reuseErr.code, .reusedRevokedSilicon)

        // Minting on the newly bound silicon matches the exact cross-platform Gen-2 golden vector!
        let gen2Outcome = state.verifyHumanAndMintProof()
        guard case .minted(let gen2Token) = gen2Outcome else {
            return XCTFail("Expected fresh gen2 swpoh1 proof after re-bind, got \(gen2Outcome)")
        }
        XCTAssertEqual(gen2Token.pqDid, originalDid)
        XCTAssertEqual(gen2Token.enclaveDeviceId, "enclave-silicon-gen2")
        XCTAssertEqual(gen2Token.counter, 2)
        XCTAssertEqual(gen2Token.sha256DigestHex, SwpohEngine.goldenGen2Sha256Hex)
        XCTAssertEqual(gen2Token.tokenString, SwpohEngine.goldenGen2TokenString)
    }

    // MARK: - 4. Monotonic 6-Step Setup Loop FSM & Identity-Preserving Hardware Re-Introspection

    func testMonotonicSixStepSetupFsmGatesHighRiskSigningAndPreservesIdentityOnReintrospect() {
        var state = HardwareSetupAndHumanPqState(
            selectedTab: .sovereignSetupLoop,
            detectedTier: .flagship8Gb,
            swpoh: SwpohAttestationState(),
            setupFsm: SovereignSetupFsmState()
        )
        let originalDid = state.swpoh.pqDid

        // Initially 0/6 complete and high-risk PQ/PoH signing is LOCKED
        XCTAssertEqual(state.setupFsm.completedCount, 0)
        XCTAssertFalse(state.isHighRiskSigningUnlocked)
        if case .permitted = state.evaluateHighRiskPqPohSigningGate() {
            XCTFail("High-risk PQ/PoH signing MUST stay locked before Steps 4 & 5")
        }

        // Skipping ahead to Step 4 fails closed monotonically
        let skipAttempt = state.advanceSetupStep(.pqKeyGenesisOrRestore)
        guard case .blocked(_, let missingPrereq, _) = skipAttempt else {
            return XCTFail("Skipping directly to Step 4 MUST fail closed")
        }
        XCTAssertEqual(missingPrereq, .probeHardware)
        XCTAssertEqual(state.setupFsm.completedCount, 0)

        // Advance Steps 1 -> 2 -> 3 -> 4: high-risk signing STILL locked until Step 5!
        XCTAssertEqual(state.advanceSetupStep(.probeHardware), .completed(step: .probeHardware, completedCount: 1))
        XCTAssertEqual(state.advanceSetupStep(.lockModelAndKv), .completed(step: .lockModelAndKv, completedCount: 2))
        XCTAssertEqual(state.advanceSetupStep(.privacyBubbleAndPermissions), .completed(step: .privacyBubbleAndPermissions, completedCount: 3))
        XCTAssertEqual(state.advanceSetupStep(.pqKeyGenesisOrRestore), .completed(step: .pqKeyGenesisOrRestore, completedCount: 4))
        XCTAssertFalse(state.isHighRiskSigningUnlocked, "High-risk signing MUST stay locked until Step 5 enclave bind also finishes")

        // Step 5 unlocks high-risk PQ/PoH signing and mints swpoh1 proof
        XCTAssertEqual(state.advanceSetupStep(.humanBehindKeyEnclaveBind), .completed(step: .humanBehindKeyEnclaveBind, completedCount: 5))
        XCTAssertTrue(state.isHighRiskSigningUnlocked)
        XCTAssertEqual(state.swpoh.counter, 1)
        guard case .permitted(let permittedDid, let tokenStr) = state.evaluateHighRiskPqPohSigningGate() else {
            return XCTFail("Expected high-risk PQ/PoH signing permitted after Steps 4 & 5")
        }
        XCTAssertEqual(permittedDid, originalDid)
        XCTAssertTrue(tokenStr.hasPrefix("swpoh1:"))

        // Live Re-Introspect Hardware mid-setup switches silicon & refreshes plan WITHOUT losing PQ DID, counter, or Steps 4 & 5!
        state.selectSiliconTier(.flagship12GbAvf)
        let reprobed = state.reintrospectHardwarePreservingIdentity()
        XCTAssertEqual(reprobed.recommendedSubstrate, .androidAvfPkvmPodman)
        XCTAssertEqual(state.swpoh.pqDid, originalDid)
        XCTAssertEqual(state.swpoh.counter, 1)
        XCTAssertTrue(state.isHighRiskSigningUnlocked)
        XCTAssertTrue(state.setupFsm.completedSteps.contains(.pqKeyGenesisOrRestore))
        XCTAssertTrue(state.setupFsm.completedSteps.contains(.humanBehindKeyEnclaveBind))
        XCTAssertEqual(state.appliedHardwarePlan?.selectedSubstrate, .androidAvfPkvmPodman)

        // Complete Step 6 -> 6/6 Ready & trigger all 3 next-step pills
        XCTAssertEqual(state.advanceSetupStep(.offlineVerificationAndReady), .completed(step: .offlineVerificationAndReady, completedCount: 6))
        XCTAssertTrue(state.setupFsm.isAllComplete)

        state.triggerNextStepAction(.buildFirstAppByVoice)
        XCTAssertEqual(state.setupFsm.lastNextStepAction, .buildFirstAppByVoice)
        state.triggerNextStepAction(.openPqWallet)
        XCTAssertEqual(state.setupFsm.lastNextStepAction, .openPqWallet)
        state.triggerNextStepAction(.exportOfflineProofQr)
        XCTAssertEqual(state.selectedTab, .humanBehindKey)
        XCTAssertNotNil(state.swpoh.lastProof)
    }

    // MARK: - 5. Exhaustive SF Symbol Validation (0 Invalid Symbols, Never "lock.hardware.fill")

    func testAllSfSymbolsAreValidAndNeverUseLockHardwareFill() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate package root
            .appendingPathComponent("Sources/SelfwareSubstrateUI/HardwareSetupAndHumanPqView.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)

        XCTAssertFalse(
            source.contains("lock.hardware.fill"),
            "Forbidden invalid SF Symbol 'lock.hardware.fill' found in HardwareSetupAndHumanPqView.swift!"
        )

        // Extract every quoted string passed to Image(systemName: ...) or returned from sfSymbol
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
        // Also add all enum sfSymbol computed properties
        for tab in HardwareSetupStudioTab.allCases {
            discoveredSymbols.insert(tab.sfSymbol)
        }
        for action in SetupNextStepAction.allCases {
            discoveredSymbols.insert(action.sfSymbol)
        }

        XCTAssertGreaterThanOrEqual(discoveredSymbols.count, 10, "Expected to audit >= 10 distinct SF Symbols")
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

    // MARK: - 6. Real 2x Retina ImageRenderer + NSHostingView HIG Visual Layout Audit (375pt, 760pt Bento, AX4, RTL)

    @MainActor
    func testAllThreeTabsPass2xRetinaHigAuditAt375ptWideBentoAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let tab: HardwareSetupStudioTab
            let expectedMinTargets: Int
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "tab1_hardware_375pt_standard",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                tab: .hardwareIntrospection,
                expectedMinTargets: 20
            ),
            AuditProfile(
                name: "tab1_hardware_375pt_AX4",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                tab: .hardwareIntrospection,
                expectedMinTargets: 20
            ),
            AuditProfile(
                name: "tab1_hardware_375pt_RTL",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                tab: .hardwareIntrospection,
                expectedMinTargets: 20
            ),
            AuditProfile(
                name: "tab1_hardware_760pt_bento_2col",
                width: 760,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                tab: .hardwareIntrospection,
                expectedMinTargets: 20
            ),
            AuditProfile(
                name: "tab2_swpoh1_375pt_AX4",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                tab: .humanBehindKey,
                expectedMinTargets: 12
            ),
            AuditProfile(
                name: "tab2_swpoh1_375pt_RTL",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                tab: .humanBehindKey,
                expectedMinTargets: 12
            ),
            AuditProfile(
                name: "tab2_swpoh1_760pt_bento_2col",
                width: 760,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                tab: .humanBehindKey,
                expectedMinTargets: 12
            ),
            AuditProfile(
                name: "tab3_setup_375pt_AX4",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                tab: .sovereignSetupLoop,
                expectedMinTargets: 11
            ),
            AuditProfile(
                name: "tab3_setup_375pt_RTL",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                tab: .sovereignSetupLoop,
                expectedMinTargets: 11
            ),
            AuditProfile(
                name: "tab3_setup_760pt_bento_2col",
                width: 760,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                tab: .sovereignSetupLoop,
                expectedMinTargets: 11
            ),
        ]

        for profile in profiles {
            let state = HardwareSetupAndHumanPqState.sampleDeterministicState(
                selectedTab: profile.tab,
                tier: .flagship8Gb,
                mintInitialProof: true,
                completedSetupSteps: [.probeHardware, .lockModelAndKv]
            )
            let view = HardwareSetupAndHumanPqView(
                initialState: state,
                scrollable: false,
                onClose: {}
            )

            // 1. Real 2x Retina ImageRenderer CGImage audit (detects any horizontal viewport bleed)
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

            // 2. Host in NSHostingView + NSWindow and audit every interactive target >= 44pt, 0 bleed, 0 overlap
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
            let measureHeight: CGFloat = 5200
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
                "[\(profile.name)]: expected >= \(profile.expectedMinTargets) interactive touch targets, found \(targets.count) (\(targets.map(\.id)))"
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
            window.contentView = nil
            #endif
        }
    }
}
