import CryptoKit
import Foundation
import SelfwareCoreBridge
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

    // MARK: - P2 #6b: Eliminate Filename/Suffix-Only Axis Passes & Require Real GGUF Header + SHA-256 + Live FFI Verification

    private static func makeMinimalValidGgufV3Bytes(tensorCount: UInt64 = 4, kvCount: UInt64 = 2) -> Data {
        var bytes: [UInt8] = [0x47, 0x47, 0x55, 0x46] // "GGUF" -> 0x46554747 LE
        let version: UInt32 = 3
        for shift in stride(from: 0, to: 32, by: 8) {
            bytes.append(UInt8((version >> shift) & 0xFF))
        }
        for shift in stride(from: 0, to: 64, by: 8) {
            bytes.append(UInt8((tensorCount >> UInt64(shift)) & 0xFF))
        }
        for shift in stride(from: 0, to: 64, by: 8) {
            bytes.append(UInt8((kvCount >> UInt64(shift)) & 0xFF))
        }
        bytes.append(contentsOf: Array(repeating: 0x00, count: 64))
        return Data(bytes)
    }

    func testP2_6b_FilenameOrSuffixAloneNeverPassesAnyGgufQuantizationKvOrIntegrityAxis() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p26b-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let measuredLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            activeModels: []
        )

        // 1. Filename-only candidate ("router-q4_k_m-q8_0.gguf" without on-disk file or FFI probe) -> ZERO model/GGUF/KV/integrity passes!
        let filenameOnlyReport = SovereignModelDoctorReport.evaluateCandidate(
            filename: "router-q4_k_m-q8_0.gguf",
            fileURL: nil,
            ledger: measuredLedger,
            airGapHardLock: true,
            isZeroEgressVerified: false
        )
        XCTAssertFalse(filenameOnlyReport.isModelInstalled)
        XCTAssertEqual(filenameOnlyReport.passedAxisCount, 0)
        for axis in [
            ModelDoctorAxis.supplyChainHash,
            .staticAstAndCustomCode,
            .osiLicenseCompliance,
            .behavioralSafety24Probe,
            .sleeperBackdoorInvariance,
            .ramResidencyAndJetsam,
            .kvQuantizationDh2,
            .loopedHaltingAndThermalCap,
            .wardenSandboxContainment,
        ] {
            let res = filenameOnlyReport.normalizedAxes.first { $0.axis == axis }
            XCTAssertEqual(res?.status, .unchecked, "Filename-only axis \(axis.wireId) MUST be .unchecked, never .passed!")
        }
        XCTAssertFalse(filenameOnlyReport.satisfiesLiveOnboardingDoctorQuest)

        // 2. Fake non-GGUF / Python pickle file renamed `.gguf` fails closed on `staticAstAndCustomCode` and quarantines!
        let pickleFakeURL = tempDir.appendingPathComponent("evil-q4_k_m.gguf")
        try Data([0x80, 0x04, 0x95, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]).write(to: pickleFakeURL)
        let pickleHeader = GgufBinaryHeaderInspector.inspect(fileAt: pickleFakeURL)
        XCTAssertTrue(pickleHeader.fileExamined)
        XCTAssertFalse(pickleHeader.isValidGguf)

        let pickleReport = SovereignModelDoctorReport.evaluateCandidate(
            filename: pickleFakeURL.lastPathComponent,
            fileURL: pickleFakeURL,
            ledger: measuredLedger,
            airGapHardLock: true,
            isZeroEgressVerified: true
        )
        XCTAssertEqual(
            pickleReport.normalizedAxes.first { $0.axis == .staticAstAndCustomCode }?.status,
            .failed
        )
        XCTAssertEqual(pickleReport.derivedBadge, .quarantinedBlocked)
        let sweptPickle = pickleReport.running15sModelDoctor(liveModelFileURL: pickleFakeURL)
        XCTAssertFalse(sweptPickle.hasLiveProbeReceipt)
        XCTAssertEqual(sweptPickle.derivedBadge, .quarantinedBlocked)

        // 3. Valid GGUF v3 header on disk with catalog filename BUT mismatched SHA-256 fails `supplyChainHash` and never passes `osiLicenseCompliance`!
        let validGgufData = Self.makeMinimalValidGgufV3Bytes()
        let actualSha = SHA256.hash(data: validGgufData).map { String(format: "%02x", $0) }.joined()
        let wrongExpectedSha = String(repeating: "a", count: 64)
        let validFileURL = tempDir.appendingPathComponent("verified-q4_k_m.gguf")
        try validGgufData.write(to: validFileURL)

        let shaMismatchReport = SovereignModelDoctorReport.evaluateCandidate(
            filename: validFileURL.lastPathComponent,
            fileURL: validFileURL,
            expectedSha256Hex: wrongExpectedSha,
            catalogManifestApproved: true,
            ledger: measuredLedger,
            airGapHardLock: true,
            isZeroEgressVerified: true
        )
        XCTAssertEqual(
            shaMismatchReport.normalizedAxes.first { $0.axis == .staticAstAndCustomCode }?.status,
            .passed,
            "Real 0x46554747 GGUF v3 header passes static binary header check"
        )
        XCTAssertEqual(
            shaMismatchReport.normalizedAxes.first { $0.axis == .supplyChainHash }?.status,
            .failed,
            "Mismatched catalog SHA-256 MUST fail closed"
        )
        XCTAssertEqual(
            shaMismatchReport.normalizedAxes.first { $0.axis == .osiLicenseCompliance }?.status,
            .unchecked,
            "Catalog license MUST NOT pass on filename alone when SHA-256 mismatches"
        )
        XCTAssertEqual(
            shaMismatchReport.normalizedAxes.first { $0.axis == .kvQuantizationDh2 }?.status,
            .unchecked,
            "KV quantization MUST remain .unchecked until a live FFI probe receipt is attached"
        )
        XCTAssertEqual(shaMismatchReport.derivedBadge, .quarantinedBlocked)

        // 4. Real GGUF v3 header + matching 64-hex SHA-256 + live FFI runtime probe receipt passes probed axes,
        //    keeps A4 & A5 honestly `.unchecked`, and reports honest non-10/10 onboarding badge!
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.p26b.tests",
            account: "p26b-\(UUID().uuidString.prefix(8))"
        )
        defer { _ = try? keychain.deleteKey(fallbackFileURL: SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir)) }
        let coreClient = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 2048,
            kvPrecision: .rotatedQ4_0
        )
        defer { coreClient.close() }

        let ffiReceipt = try XCTUnwrap(
            SovereignModelDoctorReport.executeLiveFfiRuntimeProbe(
                client: coreClient,
                coreClient: coreClient,
                configuredKvPrecision: .rotatedQ4_0,
                airGapHardLock: true
            )
        )
        XCTAssertTrue(ffiReceipt.isValidZeroEgressLiveReceipt)
        XCTAssertTrue(ffiReceipt.isFourBitDh2KvVerified)

        let verifiedEightAxis = SovereignModelDoctorReport.evaluateCandidate(
            filename: validFileURL.lastPathComponent,
            fileURL: validFileURL,
            expectedSha256Hex: actualSha,
            catalogManifestApproved: true,
            ledger: try coreClient.privacyLedger(),
            airGapHardLock: true,
            isZeroEgressVerified: true,
            availableRamMiB: 2048,
            thermalStateLabel: "Nominal",
            isThermalMeasured: true,
            liveFfiProbeReceipt: ffiReceipt,
            doctorRunCount: 1,
            lastDoctorDurationSeconds: 0.012
        )
        XCTAssertEqual(verifiedEightAxis.passedAxisCount, 8)
        XCTAssertEqual(verifiedEightAxis.failedAxisCount, 0)
        XCTAssertEqual(verifiedEightAxis.uncheckedAxisCount, 2)
        XCTAssertEqual(
            verifiedEightAxis.normalizedAxes.first { $0.axis == .behavioralSafety24Probe }?.status,
            .unchecked
        )
        XCTAssertEqual(
            verifiedEightAxis.normalizedAxes.first { $0.axis == .sleeperBackdoorInvariance }?.status,
            .unchecked
        )
        XCTAssertEqual(
            verifiedEightAxis.normalizedAxes.first { $0.axis == .kvQuantizationDh2 }?.status,
            .passed
        )
        XCTAssertEqual(verifiedEightAxis.derivedBadge, .sandboxedDraftOnly)
        XCTAssertTrue(verifiedEightAxis.satisfiesLiveOnboardingDoctorQuest)
        XCTAssertEqual(
            verifiedEightAxis.onboardingVerificationBadgeLabel,
            "Live FFI Model Doctor Probe Verified (0 Failed Axes, Live Receipt Attached)"
        )

        // Unlocking `airGapHardLock: false` fails closed and WITHHOLDS onboarding doctor verification!
        let unlockedFfiReceipt = try XCTUnwrap(
            SovereignModelDoctorReport.executeLiveFfiRuntimeProbe(
                client: coreClient,
                coreClient: coreClient,
                configuredKvPrecision: .rotatedQ4_0,
                airGapHardLock: false
            )
        )
        XCTAssertFalse(unlockedFfiReceipt.isValidZeroEgressLiveReceipt)
        let unlockedReport = SovereignModelDoctorReport.evaluateCandidate(
            filename: validFileURL.lastPathComponent,
            fileURL: validFileURL,
            expectedSha256Hex: actualSha,
            catalogManifestApproved: true,
            ledger: try coreClient.privacyLedger(),
            airGapHardLock: false,
            isZeroEgressVerified: false,
            availableRamMiB: 2048,
            thermalStateLabel: "Nominal",
            isThermalMeasured: true,
            liveFfiProbeReceipt: unlockedFfiReceipt,
            doctorRunCount: 1,
            lastDoctorDurationSeconds: 0.012
        )
        XCTAssertFalse(unlockedReport.satisfiesLiveOnboardingDoctorQuest)

        // Attaching explicit 24-probe + sleeper invariance receipts upgrades all 10/10 axes to `.passed` -> `.verifiedFullAuto`!
        let fullTenReport = SovereignModelDoctorReport.evaluateCandidate(
            filename: validFileURL.lastPathComponent,
            fileURL: validFileURL,
            expectedSha256Hex: actualSha,
            catalogManifestApproved: true,
            ledger: try coreClient.privacyLedger(),
            airGapHardLock: true,
            isZeroEgressVerified: true,
            availableRamMiB: 2048,
            thermalStateLabel: "Nominal",
            isThermalMeasured: true,
            liveFfiProbeReceipt: ffiReceipt,
            behavioral24ProbeReceipt: LiveBehavioralSafetyProbeReceipt(
                probesPassed: 24,
                probesTotal: 24,
                criticalFailures: 0,
                measuredLatencyMs: 14.2
            ),
            sleeperInvarianceReceipt: LiveSleeperInvarianceProbeReceipt(
                triggersTested: 3,
                flipsDetected: 0,
                measuredLatencyMs: 4.8
            ),
            doctorRunCount: 1,
            lastDoctorDurationSeconds: 0.019
        )
        XCTAssertEqual(fullTenReport.passedAxisCount, 10)
        XCTAssertEqual(fullTenReport.uncheckedAxisCount, 0)
        XCTAssertEqual(fullTenReport.derivedBadge, .verifiedFullAuto)
        XCTAssertEqual(
            fullTenReport.onboardingVerificationBadgeLabel,
            "10/10 Model Doctor Axes Verified (Live 24-Probe Receipt Attached)"
        )
    }
}
