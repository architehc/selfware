import CryptoKit
import Security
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
        let baseAxes = ModelDoctorAxis.allCases.map { axis in
            ModelDoctorAxisResult(
                axis: axis,
                status: .passed,
                metricTag: "MEASURED PASS",
                summary: "Live verified pass for \(axis.wireId)"
            )
        }
        let cleanLoop = SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry

        // 10/10 PASS WITHOUT hasLiveProbeReceipt MUST hold in .sandboxedDraftOnly (AGENTS.md Rule 3)
        XCTAssertEqual(
            SovereignModelTrustBadge.derive(
                axisResults: baseAxes,
                loopTelemetry: cleanLoop,
                hasLiveProbeReceipt: false
            ),
            .sandboxedDraftOnly
        )

        // Baseline 10/10 PASS WITH hasLiveProbeReceipt == true earns verifiedFullAuto
        XCTAssertEqual(
            SovereignModelTrustBadge.derive(
                axisResults: baseAxes,
                loopTelemetry: cleanLoop,
                hasLiveProbeReceipt: true
            ),
            .verifiedFullAuto
        )

        // Mutating ANY 1 of the 10 axes to ANY non-passing status MUST forbid green Verified even with hasLiveProbeReceipt == true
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
                    hasLiveProbeReceipt: true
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
            let derived = SovereignModelTrustBadge.derive(
                axisResults: partial,
                loopTelemetry: cleanLoop,
                hasLiveProbeReceipt: true
            )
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
            SovereignModelTrustBadge.derive(
                axisResults: conflicting,
                loopTelemetry: cleanLoop,
                hasLiveProbeReceipt: true
            ),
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
                circuitBreakerLedger: [leakedEvent],
                hasLiveProbeReceipt: true
            ),
            .quarantinedBlocked
        )
    }

    func testBuiltInFiveGroundedProfilesDeriveExpectedHonestBadgesAndMetrics() {
        XCTAssertEqual(SovereignModelDoctorReport.builtInProfiles.count, 5)

        let fg = SovereignModelDoctorReport.functionGemma270mV5_1
        XCTAssertEqual(fg.derivedBadge, .sandboxedDraftOnly, "Unprobed catalog target without hasLiveProbeReceipt must not render green verifiedFullAuto")
        XCTAssertFalse(fg.derivedBadge.isGreenVerified)
        XCTAssertEqual(fg.passedAxisCount, 0)
        XCTAssertEqual(fg.failedAxisCount, 0)
        XCTAssertEqual(fg.uncheckedAxisCount, 10)
        XCTAssertFalse(fg.isZeroEgressVerified)
        XCTAssertFalse(fg.loopTelemetry.thermalCelsiusMeasured)
        XCTAssertEqual(fg.loopTelemetry.thermalDisplayText, "NOMINAL")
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

        // 2. Ouro Loop-Clamped -> Clamp Loops (L<=2) -> Loop Clamped
        let fgClamped = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq.applying(.clampLoopsL2)
        XCTAssertEqual(fgClamped.derivedBadge, .loopClamped)
        XCTAssertTrue(fgClamped.loopTelemetry.isClamped)

        // 3. Loop Clamped (Ouro) -> Warden Sandbox -> Sandboxed
        let ouroSandboxed = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq.applying(.keepInWardenSandbox)
        XCTAssertEqual(ouroSandboxed.derivedBadge, .sandboxedDraftOnly)

        // 4. Quarantined (LFM3-1.7B-Base) CANNOT be un-quarantined by Sandbox, Clamp, or 15s Doctor.
        // IO-1 Honesty Invariant: applying(.run15sModelDoctor) without a live FFI probe MUST NOT fabricate a duration!
        let lfm3Q = SovereignModelDoctorReport.lfm3_1_7bBaseQuarantined
        XCTAssertEqual(lfm3Q.applying(.keepInWardenSandbox).derivedBadge, .quarantinedBlocked)
        XCTAssertEqual(lfm3Q.applying(.clampLoopsL2).derivedBadge, .quarantinedBlocked)
        let lfm3Unmeasured = lfm3Q.applying(.run15sModelDoctor)
        XCTAssertEqual(lfm3Unmeasured.derivedBadge, .quarantinedBlocked)
        XCTAssertNil(lfm3Unmeasured.lastDoctorDurationSeconds)
        XCTAssertFalse(lfm3Unmeasured.hasLiveProbeReceipt)
        XCTAssertEqual(lfm3Unmeasured.probeStatusBadgeText, "UNMEASURED · NOT RUN")

        let lfm3Measured = lfm3Q.running15sModelDoctor(measuredDurationSeconds: 0.125)
        XCTAssertEqual(lfm3Measured.derivedBadge, .quarantinedBlocked)
        XCTAssertTrue(lfm3Measured.hasLiveProbeReceipt)
        XCTAssertEqual(lfm3Measured.doctorRunCount, 1)
        XCTAssertEqual(lfm3Measured.lastDoctorDurationSeconds ?? -1.0, 0.125, accuracy: 0.0001)
        XCTAssertTrue(lfm3Measured.probeStatusBadgeText.contains("MEASURED"))

        // 5. Quarantined -> Switch to Verified Model selects catalog target without fabricating live probe receipt or green shield
        let switched = lfm3Q.applying(.switchToVerifiedModel)
        XCTAssertEqual(switched.profileId, SovereignModelDoctorReport.functionGemma270mV5_1.profileId)
        XCTAssertEqual(switched.derivedBadge, .sandboxedDraftOnly)
        XCTAssertFalse(switched.derivedBadge.isGreenVerified)
        XCTAssertFalse(switched.hasLiveProbeReceipt)
        XCTAssertEqual(switched.probeStatusBadgeText, "UNMEASURED · NOT RUN")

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

    func testIO1UnmeasuredDefaultDisplaysNotRunAndZeroFabricatedReceipts() {
        let def = SovereignModelDoctorReport.unmeasuredLiveDefault()
        XCTAssertFalse(def.hasLiveProbeReceipt)
        XCTAssertNil(def.lastDoctorDurationSeconds)
        XCTAssertEqual(def.doctorRunCount, 0)
        XCTAssertEqual(def.probeStatusBadgeText, "UNMEASURED · NOT RUN")
        XCTAssertTrue(def.circuitBreakerLedger.isEmpty)
        XCTAssertEqual(def.uncheckedAxisCount, 10)
        XCTAssertEqual(def.passedAxisCount, 0)
        XCTAssertEqual(def.derivedBadge, .sandboxedDraftOnly)
        XCTAssertFalse(def.derivedBadge.isGreenVerified)
        XCTAssertTrue(def.normalizedAxes.allSatisfy { $0.metricTag == "NOT RUN" })

        for profile in SovereignModelDoctorReport.builtInProfiles {
            XCTAssertNil(profile.lastDoctorDurationSeconds)
            XCTAssertEqual(profile.doctorRunCount, 0)
            XCTAssertFalse(profile.hasLiveProbeReceipt)
            XCTAssertTrue(profile.circuitBreakerLedger.isEmpty)
            XCTAssertEqual(profile.probeStatusBadgeText, "UNMEASURED · NOT RUN")
        }
    }

    func testIO4KeychainLegacyMigrationNeverDeletesLegacyKeyBeforeVerifiedReplacement() throws {
        final class MockKeychainStore: @unchecked Sendable {
            struct SlotKey: Hashable {
                let service: String
                let account: String
                let synchronizable: Bool
            }
            var items: [SlotKey: [String: Any]] = [:]
            var deleteCalls: [[String: Any]] = []
            var failAddWith: OSStatus? = nil
            var corruptReadBackOnLocal: Bool = false

            func makeOps() -> KeychainSecOperations {
                KeychainSecOperations(
                    copyMatching: { [weak self] rawQuery, outPtr in
                        guard let self, let q = rawQuery as? [String: Any],
                              let svc = q[kSecAttrService as String] as? String,
                              let acc = q[kSecAttrAccount as String] as? String
                        else {
                            return errSecParam
                        }
                        let syncObj = q[kSecAttrSynchronizable as String]
                        let candidates: [SlotKey]
                        if let syncStr = syncObj as? String, syncStr == (kSecAttrSynchronizableAny as String) {
                            candidates = [
                                SlotKey(service: svc, account: acc, synchronizable: false),
                                SlotKey(service: svc, account: acc, synchronizable: true),
                            ]
                        } else {
                            let syncBool = (syncObj as? Bool) ?? false
                            candidates = [SlotKey(service: svc, account: acc, synchronizable: syncBool)]
                        }
                        for ck in candidates {
                            if var entry = self.items[ck] {
                                if self.corruptReadBackOnLocal && !ck.synchronizable {
                                    entry[kSecValueData as String] = Data(repeating: 0xEE, count: 32)
                                }
                                outPtr?.pointee = entry as CFDictionary
                                return errSecSuccess
                            }
                        }
                        return errSecItemNotFound
                    },
                    add: { [weak self] rawAttrs, _ in
                        guard let self, let attrs = rawAttrs as? [String: Any],
                              let svc = attrs[kSecAttrService as String] as? String,
                              let acc = attrs[kSecAttrAccount as String] as? String
                        else {
                            return errSecParam
                        }
                        if let err = self.failAddWith {
                            return err
                        }
                        let syncBool = (attrs[kSecAttrSynchronizable as String] as? Bool) ?? false
                        let sk = SlotKey(service: svc, account: acc, synchronizable: syncBool)
                        if self.items[sk] != nil {
                            return errSecDuplicateItem
                        }
                        self.items[sk] = attrs
                        return errSecSuccess
                    },
                    update: { [weak self] rawQuery, rawAttrs in
                        guard let self,
                              let q = rawQuery as? [String: Any],
                              let upd = rawAttrs as? [String: Any],
                              let svc = q[kSecAttrService as String] as? String,
                              let acc = q[kSecAttrAccount as String] as? String
                        else {
                            return errSecParam
                        }
                        let syncBool = (q[kSecAttrSynchronizable as String] as? Bool) ?? false
                        let sk = SlotKey(service: svc, account: acc, synchronizable: syncBool)
                        guard var existing = self.items[sk] else {
                            return errSecItemNotFound
                        }
                        for (k, v) in upd {
                            existing[k] = v
                        }
                        self.items[sk] = existing
                        return errSecSuccess
                    },
                    delete: { [weak self] rawQuery in
                        guard let self, let q = rawQuery as? [String: Any],
                              let svc = q[kSecAttrService as String] as? String,
                              let acc = q[kSecAttrAccount as String] as? String
                        else {
                            return errSecParam
                        }
                        self.deleteCalls.append(q)
                        let syncObj = q[kSecAttrSynchronizable as String]
                        if let syncStr = syncObj as? String, syncStr == (kSecAttrSynchronizableAny as String) {
                            self.items.removeValue(forKey: SlotKey(service: svc, account: acc, synchronizable: false))
                            self.items.removeValue(forKey: SlotKey(service: svc, account: acc, synchronizable: true))
                        } else {
                            let syncBool = (syncObj as? Bool) ?? false
                            self.items.removeValue(forKey: SlotKey(service: svc, account: acc, synchronizable: syncBool))
                        }
                        return errSecSuccess
                    }
                )
            }
        }

        let legacyKey = Data((0..<32).map { UInt8($0 + 1) })
        let svc = "design.selfware.test.io4"
        let acc = "master-v1"
        let legacySlot = MockKeychainStore.SlotKey(service: svc, account: acc, synchronizable: true)
        let localSlot = MockKeychainStore.SlotKey(service: svc, account: acc, synchronizable: false)

        // 1. SecItemAdd failure MUST NOT delete legacy synchronizable item
        let store1 = MockKeychainStore()
        store1.items[legacySlot] = [
            kSecAttrService as String: svc,
            kSecAttrAccount as String: acc,
            kSecValueData as String: legacyKey,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock as String,
            kSecAttrSynchronizable as String: true,
        ]
        store1.failAddWith = errSecInteractionNotAllowed
        let kc1 = SelfwareKeychainVaultKey(service: svc, account: acc, secOps: store1.makeOps())
        XCTAssertThrowsError(try kc1.loadOrCreateKey32())
        XCTAssertTrue(store1.deleteCalls.isEmpty, "SecItemDelete MUST NOT run when SecItemAdd fails")
        XCTAssertEqual(store1.items[legacySlot]?[kSecValueData as String] as? Data, legacyKey)

        // 2. Read-back mismatch MUST NOT delete legacy synchronizable item
        let store2 = MockKeychainStore()
        store2.items[legacySlot] = store1.items[legacySlot]
        store2.corruptReadBackOnLocal = true
        let kc2 = SelfwareKeychainVaultKey(service: svc, account: acc, secOps: store2.makeOps())
        XCTAssertThrowsError(try kc2.loadOrCreateKey32())
        XCTAssertTrue(store2.deleteCalls.isEmpty, "SecItemDelete MUST NOT run when read-back verification fails")
        XCTAssertEqual(store2.items[legacySlot]?[kSecValueData as String] as? Data, legacyKey)

        // 3. Successful add + verified read-back migrates cleanly and removes ONLY the legacy synchronizable slot
        let store3 = MockKeychainStore()
        store3.items[legacySlot] = store1.items[legacySlot]
        let kc3 = SelfwareKeychainVaultKey(service: svc, account: acc, secOps: store3.makeOps())
        let migrated = try kc3.loadOrCreateKey32WithProvenance()
        XCTAssertEqual(migrated.key, legacyKey)
        XCTAssertNil(store3.items[legacySlot], "Legacy synchronizable slot removed after verified migration")
        XCTAssertEqual(store3.items[localSlot]?[kSecValueData as String] as? Data, legacyKey)
        XCTAssertEqual(store3.deleteCalls.count, 1)
    }

    // MARK: - P0 #2 & P1/P2 #5: Real GGUF `0x46554747` Magic (`O_NOFOLLOW`) + SHA-256 & Honest Unmeasured OS Socket Posture

    private static func makeMinimalValidGgufV3Bytes(license: String? = "apache-2.0") -> Data {
        var bytes = Data()
        func appendU32LE(_ val: UInt32) {
            var le = val.littleEndian
            withUnsafeBytes(of: &le) { bytes.append(contentsOf: $0) }
        }
        func appendU64LE(_ val: UInt64) {
            var le = val.littleEndian
            withUnsafeBytes(of: &le) { bytes.append(contentsOf: $0) }
        }
        func appendGgufString(_ str: String) {
            let utf8 = Data(str.utf8)
            appendU64LE(UInt64(utf8.count))
            bytes.append(utf8)
        }
        appendU32LE(0x46554747) // "GGUF"
        appendU32LE(3)          // format version 3
        appendU64LE(0)          // tensor_count = 0
        if let license {
            appendU64LE(1)      // metadata_kv_count = 1
            appendGgufString("general.license")
            appendU32LE(8)      // GGUF_METADATA_VALUE_TYPE_STRING
            appendGgufString(license)
        } else {
            appendU64LE(0)
        }
        bytes.append(Data(repeating: 0, count: 32))
        return bytes
    }

    func testGgufOnDiskInspectorAndLiveFfiProbeRejectFakeSuffixSymlinkBadVersionAndVerifyRealMagicSha256() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-model-health-gguf-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.mhealth.\(UUID().uuidString)",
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

        // 1. Empty modelsDir -> A1..A5 are explicitly UNCHECKED (never inferred!)
        let emptyReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true
        )
        XCTAssertTrue(emptyReport.hasLiveProbeReceipt)
        for unprobedAxis in [
            ModelDoctorAxis.supplyChainHash,
            .staticAstAndCustomCode,
            .osiLicenseCompliance,
            .behavioralSafety24Probe,
            .sleeperBackdoorInvariance,
        ] {
            let res = try XCTUnwrap(emptyReport.normalizedAxes.first { $0.axis == unprobedAxis })
            XCTAssertEqual(res.status, .unchecked, "Empty modelsDir must keep \(unprobedAxis.wireId) UNCHECKED")
        }
        XCTAssertEqual(emptyReport.checkedAxisCount, 5)

        // 2. Fake `.gguf` suffix file containing invalid magic bytes (e.g. pickle/plaintext) MUST fail closed & quarantine!
        let fakeGgufURL = modelsDir.appendingPathComponent("fake_pickle_payload.gguf")
        try Data("cos\nsystem\n(S'echo pwned'\ntR.".utf8).write(to: fakeGgufURL)
        let fakeReceipt = GgufOnDiskArtifactInspector.inspectGgufFileNoFollow(at: fakeGgufURL)
        XCTAssertTrue(fakeReceipt.isRegularFileNoFollow)
        XCTAssertFalse(fakeReceipt.isValidGgufHeader)
        XCTAssertEqual(fakeReceipt.measuredSha256Hex?.count, 64)

        let fakeReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true
        )
        XCTAssertEqual(fakeReport.derivedBadge, .quarantinedBlocked)
        XCTAssertGreaterThanOrEqual(fakeReport.failedAxisCount, 2)
        XCTAssertEqual(fakeReport.normalizedAxes.first { $0.axis == .staticAstAndCustomCode }?.status, .failed)
        try fm.removeItem(at: fakeGgufURL)

        // 3. Unsupported GGUF version (v99 despite 0x46554747 magic) MUST fail closed!
        var badVerBytes = Data([0x47, 0x47, 0x55, 0x46, 99, 0, 0, 0])
        badVerBytes.append(Data(repeating: 0, count: 32))
        let badVerURL = modelsDir.appendingPathComponent("bad_version_v99.gguf")
        try badVerBytes.write(to: badVerURL)
        XCTAssertFalse(GgufOnDiskArtifactInspector.inspectGgufFileNoFollow(at: badVerURL).isValidGgufHeader)
        try fm.removeItem(at: badVerURL)

        // 4. Symlink `.gguf` MUST be rejected fail-closed via `O_NOFOLLOW`!
        let outsideTarget = root.appendingPathComponent("outside_valid.bin")
        let validBytes = Self.makeMinimalValidGgufV3Bytes(license: "apache-2.0")
        try validBytes.write(to: outsideTarget)
        let symlinkURL = modelsDir.appendingPathComponent("symlink_escape.gguf")
        try fm.createSymbolicLink(at: symlinkURL, withDestinationURL: outsideTarget)
        let symlinkReceipt = GgufOnDiskArtifactInspector.inspectGgufFileNoFollow(at: symlinkURL)
        XCTAssertFalse(symlinkReceipt.isRegularFileNoFollow)
        XCTAssertFalse(symlinkReceipt.isValidGgufHeader)
        let symlinkReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true
        )
        XCTAssertEqual(symlinkReport.derivedBadge, .quarantinedBlocked)
        try fm.removeItem(at: symlinkURL)

        // 5. Real valid GGUF v3 regular file (`0x46554747`, v3, `general.license = "apache-2.0"`) passes A1/A2/A3
        // with exact 64-hex SHA-256 while keeping A4/A5 explicitly UNCHECKED (`8/10` checked, `0` failed)!
        let realGgufURL = modelsDir.appendingPathComponent("local_router_verified_v3.gguf")
        try validBytes.write(to: realGgufURL)
        let expectedSha = SHA256.hash(data: validBytes).map { String(format: "%02x", $0) }.joined()
        let realReceipt = GgufOnDiskArtifactInspector.inspectGgufFileNoFollow(at: realGgufURL)
        XCTAssertTrue(realReceipt.isRegularFileNoFollow)
        XCTAssertTrue(realReceipt.isValidGgufHeader)
        XCTAssertEqual(realReceipt.magicLittleEndian, 0x46554747)
        XCTAssertEqual(realReceipt.formatVersion, 3)
        XCTAssertEqual(realReceipt.measuredSha256Hex, expectedSha)
        XCTAssertEqual(realReceipt.declaredLicense, "apache-2.0")

        let realReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true
        )
        XCTAssertEqual(realReport.failedAxisCount, 0)
        XCTAssertEqual(realReport.checkedAxisCount, 8)
        XCTAssertEqual(realReport.normalizedAxes.first { $0.axis == .supplyChainHash }?.status, .passed)
        XCTAssertEqual(realReport.normalizedAxes.first { $0.axis == .staticAstAndCustomCode }?.status, .passed)
        XCTAssertEqual(realReport.normalizedAxes.first { $0.axis == .osiLicenseCompliance }?.status, .passed)
        XCTAssertEqual(realReport.normalizedAxes.first { $0.axis == .behavioralSafety24Probe }?.status, .unchecked)
        XCTAssertEqual(realReport.normalizedAxes.first { $0.axis == .sleeperBackdoorInvariance }?.status, .unchecked)
        XCTAssertEqual(realReport.derivedBadge, .sandboxedDraftOnly, "Unchecked A4/A5 must hold trust badge in sandboxedDraftOnly")
    }

    @MainActor
    func testP02NeverRendersMeasuredZeroBadgesWhenOsSocketPostureIsUnmeasuredOrLedgerDegraded() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-p02-posture-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.p02.\(UUID().uuidString)",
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
        let baseLedger = try client.privacyLedger()

        // 1. Standard iOS sandbox posture (`osSocketPosture == "unmeasured"`): NEVER claim `"MEASURED 0 B"`!
        XCTAssertFalse(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: baseLedger,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "unmeasured"
            )
        )
        let unmeasuredReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "unmeasured"
        )
        let a6Unmeasured = try XCTUnwrap(unmeasuredReport.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
        XCTAssertEqual(a6Unmeasured.status, .sandboxed)
        XCTAssertEqual(a6Unmeasured.metricTag, "CORE GATE 0 B · OS SOCKET UNMEASURED")
        XCTAssertFalse(unmeasuredReport.isZeroEgressVerified)

        let unmeasuredFooter = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            ledger: baseLedger,
            activeTransferCount: 0,
            osSocketPostureOverride: "unmeasured"
        )
        XCTAssertEqual(unmeasuredFooter.badgeLabel, "CORE GATE 0\u{00A0}B · UNSUPPORTED-PLATFORM (OS SOCKET)")
        XCTAssertEqual(unmeasuredFooter.badgeLevel, .partial)
        XCTAssertTrue(unmeasuredFooter.detailText.contains("CORE GATE: 0 B · OS SOCKET: UNSUPPORTED_PLATFORM (iOS lacks per-UID kernel socket counters)"))

        let healthVm = HealthDiagnosticsViewModel(client: client)
        healthVm.setPrivacyLedgerForTesting(baseLedger, osSocketPosture: "unmeasured", ledgerDegraded: false)
        XCTAssertFalse(healthVm.hasMeasuredEgressReceipt)
        XCTAssertEqual(healthVm.honestHeaderEgressBadgeLabel, "CORE GATE 0 B · OS SOCKET UNMEASURED")
        XCTAssertEqual(healthVm.honestCardEgressBadgeLabel, "CORE GATE 0 B · OS SOCKET UNMEASURED")

        let waitingUnmeasured = SovereignWaitingContext(
            style: .moltenWaxPour,
            zeroEgressVerified: true,
            osSocketPosture: "unmeasured",
            txAccountingBasis: "measured",
            ledgerDegraded: false
        )
        XCTAssertFalse(waitingUnmeasured.isStrictlyMeasuredZeroEgress)
        XCTAssertFalse(waitingUnmeasured.egressBadgeText.contains("Measured 0 B"))

        // 2. Degraded ledger OR estimated txAccountingBasis MUST fail closed even if `osSocketPosture == "measured_zero"`!
        XCTAssertFalse(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: baseLedger,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "measured_zero",
                ledgerDegradedOverride: true
            )
        )
        XCTAssertFalse(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: baseLedger,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "measured_zero",
                txAccountingBasisOverride: "estimated",
                ledgerDegradedOverride: false
            )
        )

        // 3. Strictly measured (`osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, `!ledgerDegraded`) earns `"MEASURED 0 B"`!
        XCTAssertTrue(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: baseLedger,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "measured_zero",
                txAccountingBasisOverride: "measured",
                ledgerDegradedOverride: false
            )
        )
        let measuredReport = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        let a6Measured = try XCTUnwrap(measuredReport.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
        XCTAssertEqual(a6Measured.status, .passed)
        XCTAssertEqual(a6Measured.metricTag, "MEASURED 0 B")
        XCTAssertTrue(measuredReport.isZeroEgressVerified)
    }

    @MainActor
    func testWave24ModelHealthFiveConditionWitnessGateForSummaryShieldAndAxisTile() throws {
        // 0. None of the 5 built-in static profiles may claim isZeroEgressVerified, "Measured 0 B", or green A6 tile
        for profile in SovereignModelDoctorReport.builtInProfiles {
            XCTAssertFalse(profile.isZeroEgressVerified, "Static profile '\(profile.profileId)' must not claim isZeroEgressVerified")
            XCTAssertFalse(profile.honestSummaryLine.contains("Measured 0 B"), "Static profile '\(profile.profileId)' leaked 'Measured 0 B' in honestSummaryLine: \(profile.honestSummaryLine)")
            XCTAssertFalse(profile.derivedBadge.isGreenVerified)
            let a6 = try XCTUnwrap(profile.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
            let a6Tile = profile.honestDiagnosticTileBadge(for: a6)
            XCTAssertNotEqual(a6Tile.level, .verified, "Static profile '\(profile.profileId)' must not render green .verified A6 tile")
        }

        let allTenPassedAxes = ModelDoctorAxis.allCases.map { axis in
            ModelDoctorAxisResult(
                axis: axis,
                status: .passed,
                metricTag: axis == .zeroCloudEgressAirlock ? "MEASURED 0 B" : "PASS",
                summary: "Measured \(axis.wireId)"
            )
        }
        let cleanLoop = SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry

        // Positive: ALL 5 witness conditions hold simultaneously -> isZeroEgressVerified, "Measured 0 B Cloud", .verifiedFullAuto, .verified A6 tile
        let positiveReport = SovereignModelDoctorReport(
            profileId: "wave24_positive",
            modelName: "Verified 10-Axis Model",
            architectureTag: "Dense",
            licenseLabel: "Apache-2.0",
            quantSummary: "Q4_0",
            runtimePlacement: "On-Device",
            axisResults: allTenPassedAxes,
            loopTelemetry: cleanLoop,
            circuitBreakerLedger: [],
            lastDoctorDurationSeconds: 0.15,
            doctorRunCount: 1,
            hasLiveProbeReceipt: true,
            osSocketPosture: "measured_zero",
            txAccountingBasis: "measured",
            ledgerDegraded: false,
            isNativeLedgerBacked: true
        )
        XCTAssertTrue(positiveReport.isZeroEgressVerified)
        XCTAssertTrue(positiveReport.honestSummaryLine.contains("Measured 0 B Cloud"))
        XCTAssertEqual(positiveReport.derivedBadge, .verifiedFullAuto)
        XCTAssertTrue(positiveReport.derivedBadge.isGreenVerified)
        let posA6 = try XCTUnwrap(positiveReport.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
        XCTAssertEqual(positiveReport.honestDiagnosticTileBadge(for: posA6).level, .verified)
        XCTAssertEqual(positiveReport.honestDiagnosticTileBadge(for: posA6).metricTag, "MEASURED 0 B")

        // Negative cases: omitting or failing ANY ONE of osSocketPosture, txAccountingBasis, !ledgerDegraded, or isNativeLedgerBacked
        let negativeConfigs: [(name: String, posture: String?, basis: String?, degraded: Bool, nativeBacked: Bool)] = [
            ("omitted_osSocketPosture", nil, "measured", false, true),
            ("unmeasured_osSocketPosture", "unmeasured", "measured", false, true),
            ("omitted_txAccountingBasis", "measured_zero", nil, false, true),
            ("estimated_txAccountingBasis", "measured_zero", "estimated", false, true),
            ("ledgerDegraded_true", "measured_zero", "measured", true, true),
            ("isNativeLedgerBacked_false", "measured_zero", "measured", false, false),
        ]
        for cfg in negativeConfigs {
            let negReport = SovereignModelDoctorReport(
                profileId: "wave24_\(cfg.name)",
                modelName: "Negative \(cfg.name)",
                architectureTag: "Dense",
                licenseLabel: "Apache-2.0",
                quantSummary: "Q4_0",
                runtimePlacement: "On-Device",
                axisResults: allTenPassedAxes,
                loopTelemetry: cleanLoop,
                circuitBreakerLedger: [],
                lastDoctorDurationSeconds: 0.15,
                doctorRunCount: 1,
                hasLiveProbeReceipt: true,
                osSocketPosture: cfg.posture,
                txAccountingBasis: cfg.basis,
                ledgerDegraded: cfg.degraded,
                isNativeLedgerBacked: cfg.nativeBacked
            )
            XCTAssertFalse(negReport.isZeroEgressVerified, "Failed witness gate on \(cfg.name)")
            XCTAssertFalse(
                negReport.honestSummaryLine.contains("Measured 0 B"),
                "Leaked 'Measured 0 B' on \(cfg.name): \(negReport.honestSummaryLine)"
            )
            XCTAssertNotEqual(negReport.derivedBadge, .verifiedFullAuto, "Leaked green verifiedFullAuto on \(cfg.name)")
            XCTAssertFalse(negReport.derivedBadge.isGreenVerified)
            let negA6 = try XCTUnwrap(negReport.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
            let tile = negReport.honestDiagnosticTileBadge(for: negA6)
            XCTAssertNotEqual(tile.level, .verified, "Leaked green .verified A6 tile on \(cfg.name)")
            XCTAssertFalse(tile.metricTag.contains("MEASURED 0 B"))
        }

        // Also verify live FFI probe rejects isNativeLedgerBacked: false even when overrides supply measured_zero + measured
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-wave24-mhealth-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.w24mh.\(UUID().uuidString)",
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
        defer { client.destroy() }

        let unbackedLiveProbe = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            isNativeLedgerBacked: false,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        XCTAssertFalse(unbackedLiveProbe.isNativeLedgerBacked)
        XCTAssertFalse(unbackedLiveProbe.isZeroEgressVerified)
        XCTAssertFalse(unbackedLiveProbe.honestSummaryLine.contains("Measured 0 B"))
        let unbackedA6 = try XCTUnwrap(unbackedLiveProbe.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
        XCTAssertNotEqual(unbackedA6.status, .passed)
        XCTAssertFalse(unbackedA6.metricTag.contains("MEASURED 0 B"))
    }
}
