import SwiftUI
import XCTest
@testable import SelfwareSubstrateUI

final class SovereignModelHealthTests: XCTestCase {
    func testAllFiveBadgesAndTenAxesHaveDistinctWireIdsAndStrictGreenOnlyFlag() {
        XCTAssertEqual(SovereignModelTrustBadge.allCases.count, 5)
        let badgeWires = Set(SovereignModelTrustBadge.allCases.map(\.wireId))
        XCTAssertEqual(badgeWires, [
            "verified_full_auto",
            "sandboxed_draft_only",
            "loop_clamped",
            "degraded_fallback",
            "quarantined_blocked",
        ])

        for badge in SovereignModelTrustBadge.allCases {
            XCTAssertEqual(SovereignModelTrustBadge.fromWireId(badge.wireId.uppercased()), badge)
            XCTAssertEqual(badge.isGreenVerified, badge == .verifiedFullAuto)
            XCTAssertEqual(badge.isExecutionBlocked, badge == .quarantinedBlocked)
            XCTAssertFalse(badge.displayName.isEmpty)
            XCTAssertFalse(badge.statusDescription.isEmpty)
            XCTAssertFalse(badge.accessibilitySummary.isEmpty)
        }
        XCTAssertNil(SovereignModelTrustBadge.fromWireId("unknown_badge"))

        XCTAssertEqual(ModelDoctorAxis.allCases.count, 10)
        XCTAssertEqual(Set(ModelDoctorAxis.allCases.map(\.wireId)).count, 10)
        XCTAssertEqual(ModelDoctorAxis.allCases.filter(\.isCriticalSecurityAxis).count, 6)

        XCTAssertEqual(ModelHealthAction.allCases.count, 4)
        XCTAssertEqual(
            Set(ModelHealthAction.allCases.map(\.buttonTitle)),
            [
                "Keep in Warden Sandbox",
                "Clamp Loops (L<=2)",
                "Switch to Verified Model",
                "Run 15s Model Doctor",
            ]
        )
        XCTAssertEqual(Set(ModelHealthAction.allCases.map(\.accessibilityIdentifier)).count, 4)
    }

    func testHonestBadgeInvariantForbidsGreenVerifiedIfAnySingleAxisFailsOrIsUnchecked() {
        let baseAxes = SovereignModelDoctorReport.functionGemma270mV5_1.normalizedAxes
        let cleanLoop = SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry

        // AGENTS.md Rule-2 & Rule-3 Note (P2 #2 / B-P1-8):
        // Unprobed / simulated descriptors (`hasLiveProbeReceipt == false` or `isSimulatedDescriptor == true`
        // or `isModelInstalled == false`) MUST withhold green `.verifiedFullAuto` and hold in `.sandboxedDraftOnly`.
        // `.verifiedFullAuto` is earned strictly when 10/10 axes PASS AND `hasLiveProbeReceipt && !isSimulatedDescriptor && isModelInstalled`.
        XCTAssertEqual(
            SovereignModelTrustBadge.derive(axisResults: baseAxes, loopTelemetry: cleanLoop),
            .sandboxedDraftOnly
        )
        XCTAssertEqual(
            SovereignModelTrustBadge.derive(
                axisResults: baseAxes,
                loopTelemetry: cleanLoop,
                hasLiveProbeReceipt: true,
                isSimulatedDescriptor: false,
                isModelInstalled: true
            ),
            .verifiedFullAuto
        )

        // Mutating ANY 1 of the 10 axes to ANY non-passing status MUST forbid green Verified even with live receipt
        let nonPassing: [ModelDoctorAxisStatus] = [.failed, .unchecked, .degraded, .sandboxed, .clamped]
        for axis in ModelDoctorAxis.allCases {
            for badStatus in nonPassing {
                let mutated = baseAxes.map { item -> ModelDoctorAxisResult in
                    if item.axis == axis {
                        return ModelDoctorAxisResult(
                            axis: axis,
                            status: badStatus,
                            metricTag: "MUTATED",
                            summary: "Injected \(badStatus.wireId) on \(axis.wireId)"
                        )
                    }
                    return item
                }
                let derived = SovereignModelTrustBadge.derive(
                    axisResults: mutated,
                    loopTelemetry: cleanLoop,
                    hasLiveProbeReceipt: true,
                    isSimulatedDescriptor: false,
                    isModelInstalled: true
                )
                XCTAssertNotEqual(
                    derived,
                    .verifiedFullAuto,
                    "Honest invariant violated: \(axis.wireId)=\(badStatus.wireId) rendered verifiedFullAuto!"
                )
                XCTAssertFalse(derived.isGreenVerified)

                if badStatus == .failed && axis.isCriticalSecurityAxis {
                    XCTAssertEqual(derived, .quarantinedBlocked, "Critical axis \(axis.wireId) failure must quarantine")
                } else if badStatus == .unchecked {
                    XCTAssertEqual(derived, .sandboxedDraftOnly, "Unchecked axis \(axis.wireId) must hold in sandbox")
                } else if badStatus == .degraded {
                    XCTAssertEqual(derived, .degradedFallback)
                } else if badStatus == .clamped {
                    XCTAssertEqual(derived, .loopClamped)
                }
            }
        }

        // Omitting ANY 1 of the 10 axes fills it as .unchecked -> NEVER green Verified
        for omittedAxis in ModelDoctorAxis.allCases {
            let partial = baseAxes.filter { $0.axis != omittedAxis }
            XCTAssertEqual(partial.count, 9)
            let derived = SovereignModelTrustBadge.derive(axisResults: partial, loopTelemetry: cleanLoop)
            XCTAssertEqual(derived, .sandboxedDraftOnly, "Missing axis \(omittedAxis.wireId) must fail closed to sandbox")
            XCTAssertFalse(derived.isGreenVerified)
        }

        // Duplicate conflicting axis keeps worst status conservatively
        let conflicting = baseAxes + [
            ModelDoctorAxisResult(
                axis: .zeroCloudEgressAirlock,
                status: .failed,
                metricTag: "LEAK",
                summary: "Duplicate conflicting egress failure"
            ),
        ]
        XCTAssertEqual(
            SovereignModelTrustBadge.derive(axisResults: conflicting, loopTelemetry: cleanLoop),
            .quarantinedBlocked
        )

        // Any non-zero WAN egress byte leak forces quarantine even if all axes claim PASS
        let leakedEvent = CircuitBreakerEvent(
            id: "leak_1",
            timestampLabel: "NOW",
            category: .cdnEgressBlocked,
            outcome: .interceptedContained,
            title: "Unexpected WAN byte leak",
            detail: "Non-zero WAN egress detected",
            egressBytesLeaked: 64
        )
        XCTAssertEqual(
            SovereignModelTrustBadge.derive(
                axisResults: baseAxes,
                loopTelemetry: cleanLoop,
                circuitBreakerLedger: [leakedEvent]
            ),
            .quarantinedBlocked
        )
    }

    func testBuiltInFiveGroundedProfilesDeriveExpectedHonestBadgesAndMetrics() {
        XCTAssertEqual(SovereignModelDoctorReport.builtInProfiles.count, 5)

        // AGENTS.md Rule-2 Note (P2 #2 / B-P1-8):
        // Built-in static fixture profiles (`hasLiveProbeReceipt == false, isSimulatedDescriptor == true`)
        // MUST NEVER render `.verifiedFullAuto` until backed by a live installed-model probe receipt!
        let fg = SovereignModelDoctorReport.functionGemma270mV5_1
        XCTAssertFalse(fg.hasLiveProbeReceipt)
        XCTAssertTrue(fg.isSimulatedDescriptor)
        XCTAssertEqual(fg.derivedBadge, .sandboxedDraftOnly)
        XCTAssertEqual(fg.headerBadgeShortLabel, "UNPROBED FIXTURE")
        XCTAssertEqual(fg.passedAxisCount, 10)
        XCTAssertEqual(fg.failedAxisCount, 0)
        XCTAssertEqual(fg.uncheckedAxisCount, 0)
        XCTAssertTrue(fg.isZeroEgressVerified)
        XCTAssertTrue(fg.loopTelemetry.satisfiesLt2MobileBounds)

        let ouro = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq
        XCTAssertEqual(ouro.derivedBadge, .loopClamped)
        XCTAssertFalse(ouro.derivedBadge.isGreenVerified)
        XCTAssertTrue(ouro.loopTelemetry.isLoopedArchitecture)
        XCTAssertTrue(ouro.loopTelemetry.isClamped)
        XCTAssertEqual(ouro.loopTelemetry.executedLoops, 2)
        XCTAssertEqual(ouro.loopTelemetry.effectiveLayers, 48)
        XCTAssertLessThanOrEqual(ouro.loopTelemetry.residentMiB, 760)
        XCTAssertTrue(ouro.loopTelemetry.satisfiesLt2MobileBounds)

        let omni = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft
        XCTAssertEqual(omni.derivedBadge, .sandboxedDraftOnly)
        XCTAssertFalse(omni.derivedBadge.isGreenVerified)
        XCTAssertGreaterThanOrEqual(omni.uncheckedAxisCount, 2)
        XCTAssertTrue(omni.isWardenSandboxForced)

        let lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        XCTAssertEqual(lfm3Q.derivedBadge, .quarantinedBlocked)
        XCTAssertTrue(lfm3Q.derivedBadge.isExecutionBlocked)
        XCTAssertGreaterThanOrEqual(lfm3Q.failedAxisCount, 3)

        let qwen4 = SovereignModelDoctorReport.qwen4_35bA3bOffloadLan
        XCTAssertEqual(qwen4.derivedBadge, .degradedFallback)
        XCTAssertFalse(qwen4.derivedBadge.isGreenVerified)
        XCTAssertTrue(qwen4.isFallbackActive)
        XCTAssertGreaterThanOrEqual(qwen4.uncheckedAxisCount, 2)

        for profile in SovereignModelDoctorReport.builtInProfiles {
            XCTAssertEqual(SovereignModelDoctorReport.profile(forWireId: profile.profileId), profile)
            XCTAssertEqual(profile.normalizedAxes.count, 10)
            XCTAssertEqual(profile.totalEgressBytesLeaked, 0)
        }
    }

    func testLoopedDepthTelemetryEnforcesLeanLt1Lt2Lt4BoundsAndMonotoneClamp() {
        XCTAssertEqual(LoopedDepthTelemetry.thermalLoopCap(celsius: 37.5), 4)
        XCTAssertEqual(LoopedDepthTelemetry.thermalLoopCap(celsius: 41.0), 2)
        XCTAssertEqual(LoopedDepthTelemetry.thermalLoopCap(celsius: 44.9), 2)
        XCTAssertEqual(LoopedDepthTelemetry.thermalLoopCap(celsius: 45.0), 1)
        XCTAssertEqual(LoopedDepthTelemetry.thermalLoopCap(celsius: .nan), 1)

        XCTAssertEqual(LoopedDepthTelemetry.jetsamLoopCap(headroomMiB: 1400), 4)
        XCTAssertEqual(LoopedDepthTelemetry.jetsamLoopCap(headroomMiB: 1199), 2)
        XCTAssertEqual(LoopedDepthTelemetry.jetsamLoopCap(headroomMiB: 850), 2)
        XCTAssertEqual(LoopedDepthTelemetry.jetsamLoopCap(headroomMiB: 849), 1)

        // Requested loop count out of bounds clamps cleanly into 1..4
        let nominal = LoopedDepthTelemetry(
            isLoopedArchitecture: true,
            physicalLayers: 24,
            executedLoops: 9,
            requestedMaxLoops: 8,
            thermalCelsius: 36.0,
            jetsamHeadroomMiB: 2000,
            residentMiB: 760,
            perLoopKvDeltaMiB: 12,
            exitGateBits: 8,
            kvCacheBits: 4
        )
        XCTAssertEqual(nominal.requestedMaxLoops, 4)
        XCTAssertEqual(nominal.effectiveMaxLoops, 4)
        XCTAssertEqual(nominal.executedLoops, 4)
        XCTAssertEqual(nominal.effectiveLayers, 96)
        XCTAssertTrue(nominal.satisfiesLt2MobileBounds)

        let clamped = nominal.clampedToL2()
        XCTAssertTrue(clamped.isClamped)
        XCTAssertEqual(clamped.effectiveMaxLoops, 2)
        XCTAssertEqual(clamped.executedLoops, 2)
        XCTAssertEqual(clamped.effectiveLayers, 48)
        XCTAssertLessThanOrEqual(clamped.residentMiB, nominal.residentMiB)
        XCTAssertEqual(clamped.residentMiB, 736)

        // LT2 violation checks: sub-8-bit exit gate, >4-bit KV, >800 MiB RAM
        let lowGate = LoopedDepthTelemetry(isLoopedArchitecture: true, physicalLayers: 24, executedLoops: 2, requestedMaxLoops: 4, thermalCelsius: 36, jetsamHeadroomMiB: 2000, residentMiB: 700, exitGateBits: 4, kvCacheBits: 4)
        XCTAssertFalse(lowGate.satisfiesLt2MobileBounds)

        let highKv = LoopedDepthTelemetry(isLoopedArchitecture: true, physicalLayers: 24, executedLoops: 2, requestedMaxLoops: 4, thermalCelsius: 36, jetsamHeadroomMiB: 2000, residentMiB: 700, exitGateBits: 8, kvCacheBits: 8)
        XCTAssertFalse(highKv.satisfiesLt2MobileBounds)

        let overRam = LoopedDepthTelemetry(isLoopedArchitecture: true, physicalLayers: 24, executedLoops: 2, requestedMaxLoops: 4, thermalCelsius: 36, jetsamHeadroomMiB: 2000, residentMiB: 820, exitGateBits: 8, kvCacheBits: 4)
        XCTAssertFalse(overRam.satisfiesLt2MobileBounds)
    }

    func testAllOneTapContainmentAndFallbackTransitionsAreHonest() {
        // 1. Verified -> Keep in Warden Sandbox -> Sandboxed
        let fgSandboxed = SovereignModelDoctorReport.functionGemma270mV5_1.applying(.keepInWardenSandbox)
        XCTAssertEqual(fgSandboxed.derivedBadge, .sandboxedDraftOnly)
        XCTAssertTrue(fgSandboxed.isWardenSandboxForced)
        XCTAssertEqual(fgSandboxed.circuitBreakerLedger.count, SovereignModelDoctorReport.functionGemma270mV5_1.circuitBreakerLedger.count + 1)

        // Repeated tap preserves strictly unique event IDs
        let fgSandboxedTwice = fgSandboxed.applying(.keepInWardenSandbox)
        XCTAssertEqual(Set(fgSandboxedTwice.circuitBreakerLedger.map(\.id)).count, fgSandboxedTwice.circuitBreakerLedger.count)

        // 2. Verified -> Clamp Loops (L<=2) -> Loop Clamped
        let fgClamped = SovereignModelDoctorReport.functionGemma270mV5_1.applying(.clampLoopsL2)
        XCTAssertEqual(fgClamped.derivedBadge, .loopClamped)
        XCTAssertTrue(fgClamped.loopTelemetry.isClamped)

        // 3. Loop Clamped (Ouro) -> Warden Sandbox -> Sandboxed
        let ouroSandboxed = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq.applying(.keepInWardenSandbox)
        XCTAssertEqual(ouroSandboxed.derivedBadge, .sandboxedDraftOnly)

        // 4. Quarantined (LFM3-1.7B-Base) CANNOT be un-quarantined by Sandbox, Clamp, or 15s Doctor
        let lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        XCTAssertEqual(lfm3Q.applying(.keepInWardenSandbox).derivedBadge, .quarantinedBlocked)
        XCTAssertEqual(lfm3Q.applying(.clampLoopsL2).derivedBadge, .quarantinedBlocked)
        let lfm3Doctor = lfm3Q.applying(.run15sModelDoctor)
        XCTAssertEqual(lfm3Doctor.derivedBadge, .quarantinedBlocked)
        XCTAssertEqual(lfm3Doctor.doctorRunCount, lfm3Q.doctorRunCount + 1)
        XCTAssertLessThanOrEqual(lfm3Doctor.lastDoctorDurationSeconds ?? 99.0, 15.0)

        // 5. Quarantined -> Switch to Verified Model -> unprobed FunctionGemma fixture baseline (sandboxed until live probe receipt; AGENTS.md Rule-2 / B-P1-8)
        let switched = lfm3Q.applying(.switchToVerifiedModel)
        XCTAssertEqual(switched.profileId, SovereignModelDoctorReport.functionGemma270mV5_1.profileId)
        XCTAssertFalse(switched.derivedBadge.isExecutionBlocked)
        XCTAssertEqual(switched.derivedBadge, .sandboxedDraftOnly)
        XCTAssertFalse(switched.derivedBadge.isGreenVerified)

        // 6. Sandboxed draft & Degraded LAN offload NEVER fabricate green after 15s Doctor sweep
        let omniDoctor = SovereignModelDoctorReport.lfm3Omni2bLoopedLatentDraft.applying(.run15sModelDoctor)
        XCTAssertEqual(omniDoctor.derivedBadge, .sandboxedDraftOnly)
        XCTAssertFalse(omniDoctor.derivedBadge.isGreenVerified)

        let qwenDoctor = SovereignModelDoctorReport.qwen4_35bA3bOffloadLan.applying(.run15sModelDoctor)
        XCTAssertEqual(qwenDoctor.derivedBadge, .degradedFallback)
        XCTAssertFalse(qwenDoctor.derivedBadge.isGreenVerified)
    }

    func testAllFiveBadgePalettesClearWcagAaAndAaaContrast() {
        for badge in SovereignModelTrustBadge.allCases {
            let inkRatio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: badge.inkHex,
                backgroundHex: badge.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(inkRatio, 7.0, "Primary ink on '\(badge.wireId)' failed WCAG AAA 7:1 (got \(inkRatio))")

            let mutedRatio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: badge.mutedHex,
                backgroundHex: badge.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(mutedRatio, 4.5, "Muted ink on '\(badge.wireId)' failed WCAG AA 4.5:1 (got \(mutedRatio))")

            let accentRatio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: badge.accentHex,
                backgroundHex: badge.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(accentRatio, 4.5, "Accent ink on '\(badge.wireId)' failed WCAG AA 4.5:1 (got \(accentRatio))")
        }
    }

    func testSwiftUiSheetInstantiatesCleanlyAcrossAllProfilesAndCodableRoundTrip() throws {
        let encoder = JSONEncoder()
        let decoder = JSONDecoder()
        for profile in SovereignModelDoctorReport.builtInProfiles {
            let data = try encoder.encode(profile)
            let decoded = try decoder.decode(SovereignModelDoctorReport.self, from: data)
            XCTAssertEqual(decoded, profile)
            XCTAssertEqual(decoded.derivedBadge, profile.derivedBadge)

            let sheet = SovereignModelHealthSheet(initialReport: profile)
            XCTAssertEqual(sheet.availableProfiles.count, 5)
        }
    }
}
